//! Scoped persistence: each request loads only the entities it touches into a `World`, runs the *unchanged*
//! deterministic engine, and commits the differences in one conditional transaction. Uniqueness (serials),
//! idempotency (the reward ledger) and optimistic concurrency (a version per entity) are enforced by DynamoDB
//! conditions, so any number of Lambda instances can run at once.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use strandlings_core::contract::DeviceCommand;
use strandlings_core::engine::World;
use strandlings_core::model::{AutonomyConfig, Event, Exchange, Ms, Quest, AuditEntry, Strandling};
use strandlings_core::passport;

use crate::kv::{Cond, Kv, KvError, KvItem, WriteOp};

/// Sequence numbers are handed out in blocks per mutating request so events stay ordered across Lambdas.
pub const SEQ_BLOCK: i64 = 1000;
pub const FAR_FUTURE: &str = "9999999999999";
const EVENT_TTL_S: i64 = 24 * 3600;
const AUDIT_TTL_S: i64 = 90 * 24 * 3600;

#[derive(Debug)]
pub enum StoreError {
    /// Another request changed something this one read: reload and run again.
    Conflict(String),
    Other(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Conflict(m) => write!(f, "conflict: {m}"),
            StoreError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl From<KvError> for StoreError {
    fn from(e: KvError) -> Self {
        match e {
            KvError::Conflict(m) => StoreError::Conflict(m),
            KvError::Other(m) => StoreError::Other(m),
        }
    }
}

type R<T> = Result<T, StoreError>;

fn other<E: std::fmt::Display>(e: E) -> StoreError {
    StoreError::Other(e.to_string())
}

/// What a request needs in memory.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub agents: BTreeSet<String>,
    pub all_creatures: bool,
    /// Also load the friends of the loaded creatures (public profile, device state).
    pub friends: bool,
    pub quests: bool,
    /// After loading quests, also load the participants of this quest.
    pub quest_id: Option<String>,
    pub exchanges: bool,
    pub exchange_id: Option<String>,
    pub serials: bool,
    pub events: usize,
    pub audit: usize,
    pub counters: bool,
    /// Reserve sequence blocks for events and audit rows (any request that can record something).
    pub reserve: bool,
    /// Load the idempotency ledger of the loaded creatures (requests that can grant or complete things).
    pub ledger: bool,
    /// Resolve a public id to its creature first.
    pub public_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct CreatureRow {
    doc: String,
    outbox: String,
    cmd_seq: i64,
    compliments: String,
    v: i64,
    due: String,
}

#[derive(Clone, Debug, Default)]
struct Baseline {
    creatures: BTreeMap<String, CreatureRow>,
    quests: BTreeMap<String, (String, i64)>,
    exchanges: BTreeMap<String, (String, i64)>,
    ledger: BTreeSet<String>,
    serials: BTreeSet<String>,
    config: Option<(String, i64)>,
    seq_start: u64,
    audit_start: u64,
    infer: BTreeMap<String, usize>,
    infer_global: usize,
}

pub struct Loaded {
    pub world: World,
    base: Baseline,
}

impl Loaded {
    /// Moves the world into the engine; the baseline stays here for the diff at commit time.
    pub fn take_world(&mut self) -> World {
        std::mem::take(&mut self.world)
    }
}

pub struct Store {
    kv: Arc<dyn Kv>,
    public_secret: Vec<u8>,
    default_demo_mode: bool,
}

// ------------------------------------------------------------------ keys and time

fn civil(ms: i64) -> (i64, u32, u32, u32, u32) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32)
}

pub fn hour_key(ms: i64) -> String {
    let (y, m, d, h, _) = civil(ms);
    format!("{y:04}{m:02}{d:02}{h:02}")
}

pub fn day_key(ms: i64) -> String {
    let (y, m, d, _, _) = civil(ms);
    format!("{y:04}{m:02}{d:02}")
}

fn minute_key(ms: i64) -> String {
    let (y, m, d, h, mi) = civil(ms);
    format!("{y:04}{m:02}{d:02}{h:02}{mi:02}")
}

fn ledger_loc(key: &str) -> (String, String) {
    match key.split_once(':') {
        Some((head, _)) if head == "quest-complete" || head == "exchange" => ("LEDGER#GLOBAL".into(), key.into()),
        Some((agent, rest)) => (format!("LEDGER#{agent}"), rest.into()),
        None => ("LEDGER#GLOBAL".into(), key.into()),
    }
}

fn due_sk(due: &str, id: &str) -> String {
    format!("{due:0>13}#{id}")
}

impl Store {
    pub fn new(kv: Arc<dyn Kv>, public_secret: Vec<u8>, default_demo_mode: bool) -> Self {
        Self { kv, public_secret, default_demo_mode }
    }

    pub fn kv(&self) -> &Arc<dyn Kv> {
        &self.kv
    }

    fn parse_creature(item: &KvItem) -> R<(Strandling, CreatureRow)> {
        let doc = item.get("doc").ok_or_else(|| other("creature item has no doc"))?;
        let s: Strandling = serde_json::from_str(doc).map_err(other)?;
        let row = CreatureRow {
            doc: serde_json::to_string(&s).map_err(other)?,
            outbox: item.get("outbox").unwrap_or("[]").to_string(),
            cmd_seq: item.num("cmd_seq"),
            compliments: item.get("compliments").unwrap_or("[]").to_string(),
            v: item.num("v"),
            due: item.get("due").unwrap_or(FAR_FUTURE).to_string(),
        };
        Ok((s, row))
    }

    fn put_creature(world: &mut World, base: &mut Baseline, item: &KvItem) -> R<()> {
        let (s, mut row) = Self::parse_creature(item)?;
        let id = s.agent_id.clone();
        let outbox: Vec<DeviceCommand> = serde_json::from_str(&row.outbox).map_err(other)?;
        let comp: Vec<String> = serde_json::from_str(&row.compliments).map_err(other)?;
        row.outbox = serde_json::to_string(&outbox).map_err(other)?;
        row.compliments = serde_json::to_string(&comp).map_err(other)?;
        if !outbox.is_empty() {
            world.outbox.insert(id.clone(), outbox);
        }
        if row.cmd_seq > 0 {
            world.cmd_seq.insert(id.clone(), row.cmd_seq as u64);
        }
        world.compliments.extend(comp);
        world.serials.insert(s.serial_number.clone(), id.clone());
        base.creatures.insert(id.clone(), row);
        world.strandlings.insert(id, s);
        Ok(())
    }

    async fn load_creature(&self, world: &mut World, base: &mut Baseline, id: &str) -> R<bool> {
        if world.strandlings.contains_key(id) {
            return Ok(true);
        }
        match self.kv.get(&format!("CREATURE#{id}"), "META").await? {
            Some(item) => {
                Self::put_creature(world, base, &item)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub async fn load(&self, scope: &Scope, now: Ms) -> R<Loaded> {
        let mut world = World::default();
        let mut base = Baseline::default();

        // config
        match self.kv.get("CONFIG", "META").await? {
            Some(item) => {
                let cfg: AutonomyConfig = serde_json::from_str(item.get("config").unwrap_or("{}")).map_err(other)?;
                world.config = cfg;
                world.demo_mode = item.get("demo_mode") == Some("true");
                base.config = Some((Self::config_json(&world), item.num("v")));
            }
            None => world.demo_mode = self.default_demo_mode,
        }

        // creatures
        let mut ids: BTreeSet<String> = scope.agents.clone();
        if let Some(pid) = &scope.public_id {
            if let Some(p) = self.kv.get(&format!("PUBLIC#{pid}"), "META").await? {
                if let Some(a) = p.get("agent") {
                    ids.insert(a.to_string());
                }
            }
        }
        if scope.all_creatures {
            for item in self.kv.query_gsi("ROSTER", None).await? {
                Self::put_creature(&mut world, &mut base, &item)?;
            }
        }
        for id in &ids {
            self.load_creature(&mut world, &mut base, id).await?;
        }

        // quests and exchanges (whole partitions: tens of small items at event scale)
        if scope.quests {
            for item in self.kv.query("QUESTS", None, None, false).await? {
                let q: Quest = serde_json::from_str(item.get("doc").unwrap_or("{}")).map_err(other)?;
                base.quests.insert(q.id.clone(), (serde_json::to_string(&q).map_err(other)?, item.num("v")));
                world.quests.insert(q.id.clone(), q);
            }
            if let Some(qid) = &scope.quest_id {
                if let Some(q) = world.quests.get(qid).cloned() {
                    for p in &q.participants {
                        self.load_creature(&mut world, &mut base, p).await?;
                    }
                }
            }
        }
        if scope.exchanges {
            for item in self.kv.query("EXCHANGES", None, None, false).await? {
                let x: Exchange = serde_json::from_str(item.get("doc").unwrap_or("{}")).map_err(other)?;
                base.exchanges.insert(x.id.clone(), (serde_json::to_string(&x).map_err(other)?, item.num("v")));
                world.exchanges.insert(x.id.clone(), x);
            }
            if let Some(xid) = &scope.exchange_id {
                if let Some(x) = world.exchanges.get(xid).cloned() {
                    for p in [&x.from, &x.to] {
                        self.load_creature(&mut world, &mut base, p).await?;
                    }
                }
            }
        }
        if scope.friends {
            let friends: Vec<String> = world.strandlings.values().flat_map(|s| s.friends.clone()).collect();
            for f in friends {
                self.load_creature(&mut world, &mut base, &f).await?;
            }
            // Partners of this creature's quests are named on the passport.
            let partners: Vec<String> = world.quests.values().filter(|q| q.participants.iter().any(|p| ids.contains(p))).flat_map(|q| q.participants.clone()).collect();
            for p in partners {
                self.load_creature(&mut world, &mut base, &p).await?;
            }
        }
        if scope.serials {
            for item in self.kv.query("SERIALS", None, None, false).await? {
                world.serials.insert(item.sk.clone(), item.get("agent").unwrap_or("").to_string());
                base.serials.insert(item.sk);
            }
        }

        // idempotency ledger: the loaded creatures' keys plus the global ones
        if scope.ledger {
            let agents: Vec<String> = world.strandlings.keys().cloned().collect();
            for a in agents {
                for item in self.kv.query(&format!("LEDGER#{a}"), None, None, false).await? {
                    let key = format!("{a}:{}", item.sk);
                    base.ledger.insert(key.clone());
                    world.ledger.insert(key);
                }
            }
            for item in self.kv.query("LEDGER#GLOBAL", None, None, false).await? {
                base.ledger.insert(item.sk.clone());
                world.ledger.insert(item.sk);
            }
        }

        // recent events and audit entries for the dashboard and the presenter
        if scope.events > 0 {
            let mut rows = vec![];
            for hour in [now, now - 3_600_000] {
                rows.extend(self.kv.query(&format!("EVENT#{}", hour_key(hour)), None, Some(scope.events), true).await?);
            }
            let mut evs: Vec<Event> = rows.iter().filter_map(|i| serde_json::from_str(i.get("doc")?).ok()).collect();
            evs.sort_by_key(|e| e.seq);
            let skip = evs.len().saturating_sub(scope.events);
            world.events = evs.into_iter().skip(skip).collect::<VecDeque<_>>();
        }
        if scope.audit > 0 {
            let mut rows = vec![];
            for t in [now, now - 86_400_000] {
                rows.extend(self.kv.query(&format!("AUDIT#{}", day_key(t)), None, Some(scope.audit), true).await?);
            }
            let mut a: Vec<AuditEntry> = rows.iter().filter_map(|i| serde_json::from_str(i.get("doc")?).ok()).collect();
            a.sort_by_key(|e| e.seq);
            world.audit = a;
        }

        // inference counters become synthetic timestamps so the engine's own cap logic applies
        if scope.counters {
            let hour = hour_key(now);
            let agents: Vec<String> = world.strandlings.keys().cloned().collect();
            for a in agents {
                let n = self.kv.get(&format!("INFER#{a}#{hour}"), "META").await?.map(|i| i.num("n")).unwrap_or(0) as usize;
                if n > 0 {
                    world.inference_device.insert(a.clone(), std::iter::repeat_n(now, n).collect());
                }
                base.infer.insert(a, n);
            }
            let g = self.kv.get(&format!("INFERG#{}", minute_key(now)), "META").await?.map(|i| i.num("n")).unwrap_or(0) as usize;
            world.inference_global = std::iter::repeat_n(now, g).collect();
            base.infer_global = g;
        }

        // sequence blocks
        if scope.reserve {
            let top = self.kv.add_counter("SEQ", "META", SEQ_BLOCK, None).await?;
            world.seq = (top - SEQ_BLOCK) as u64;
            let atop = self.kv.add_counter("AUDITSEQ", "META", SEQ_BLOCK, None).await?;
            world.audit_seq = (atop - SEQ_BLOCK) as u64;
        }
        base.seq_start = world.seq;
        base.audit_start = world.audit_seq;
        Ok(Loaded { world, base })
    }

    fn config_json(world: &World) -> String {
        serde_json::to_string(&(&world.config, world.demo_mode)).unwrap_or_default()
    }

    fn public_loc(&self, agent: &str, rotation: u32) -> String {
        format!("PUBLIC#{}", passport::public_id(&self.public_secret, agent, rotation))
    }

    /// Writes the differences between what was loaded and what the engine left behind.
    pub async fn commit(&self, loaded: &Loaded, world: &World, now: Ms) -> R<CommitStats> {
        let base = &loaded.base;
        let cloud_interval_s = world.config.cloud_decision_interval_s;
        let mut ops: Vec<WriteOp> = vec![];
        let mut stats = CommitStats::default();

        // creatures
        for (id, s) in &world.strandlings {
            let doc = serde_json::to_string(s).map_err(other)?;
            let outbox = serde_json::to_string(&world.outbox.get(id).cloned().unwrap_or_default()).map_err(other)?;
            let cmd_seq = world.cmd_seq.get(id).copied().unwrap_or(0) as i64;
            let prefix = format!("{id}:");
            let mut comp: Vec<&String> = world.compliments.iter().filter(|k| k.starts_with(&prefix)).collect();
            comp.sort();
            let compliments = serde_json::to_string(&comp).map_err(other)?;
            let awakened = s.awakened_at.is_some();
            match base.creatures.get(id) {
                None => {
                    let due = if awakened { (now + cloud_interval_s as i64 * 1000).to_string() } else { FAR_FUTURE.to_string() };
                    let item = KvItem::new(format!("CREATURE#{id}"), "META")
                        .with("doc", doc)
                        .with("outbox", outbox)
                        .with("cmd_seq", cmd_seq.to_string())
                        .with("compliments", compliments)
                        .with("v", "1")
                        .with("due", due.clone())
                        .with("gsi1pk", "ROSTER")
                        .with("gsi1sk", due_sk(&due, id));
                    ops.push(WriteOp::Put { item, cond: Cond::NotExists });
                    stats.creatures += 1;
                }
                Some(row) => {
                    let changed = row.doc != doc || row.outbox != outbox || row.cmd_seq != cmd_seq || row.compliments != compliments;
                    // First awakening schedules the first cloud decision; a reset takes the creature out of the schedule.
                    let new_due = match (awakened, row.due.as_str() == FAR_FUTURE) {
                        (true, true) => Some((now + cloud_interval_s as i64 * 1000).to_string()),
                        (false, false) => Some(FAR_FUTURE.to_string()),
                        _ => None,
                    };
                    if changed || new_due.is_some() {
                        let mut set = vec![("doc".to_string(), doc), ("outbox".into(), outbox), ("cmd_seq".into(), cmd_seq.to_string()), ("compliments".into(), compliments), ("v".into(), (row.v + 1).to_string())];
                        if let Some(d) = new_due {
                            set.push(("gsi1sk".into(), due_sk(&d, id)));
                            set.push(("due".into(), d));
                        }
                        ops.push(WriteOp::Update { pk: format!("CREATURE#{id}"), sk: "META".into(), set, cond: Cond::AttrEq("v".into(), row.v.to_string()) });
                        stats.creatures += 1;
                    }
                }
            }
            // public id mapping follows consent and rotation
            let before = base.creatures.get(id).and_then(|r| serde_json::from_str::<Strandling>(&r.doc).ok());
            let (old_on, old_rot) = before.map(|b| (b.public.consent, b.public.rotation)).unwrap_or((false, 0));
            if (old_on, old_rot) != (s.public.consent, s.public.rotation) {
                if old_on {
                    ops.push(WriteOp::Delete { pk: self.public_loc(id, old_rot), sk: "META".into() });
                }
                if s.public.consent {
                    ops.push(WriteOp::Put { item: KvItem::new(self.public_loc(id, s.public.rotation), "META").with("agent", id.clone()), cond: Cond::None });
                }
            }
        }

        // quests and exchanges
        for (id, q) in &world.quests {
            let doc = serde_json::to_string(q).map_err(other)?;
            match base.quests.get(id) {
                None => ops.push(WriteOp::Put { item: KvItem::new("QUESTS", id.clone()).with("doc", doc).with("v", "1"), cond: Cond::NotExists }),
                Some((old, v)) if *old != doc => ops.push(WriteOp::Put { item: KvItem::new("QUESTS", id.clone()).with("doc", doc).with("v", (v + 1).to_string()), cond: Cond::AttrEq("v".into(), v.to_string()) }),
                _ => {}
            }
        }
        for id in base.quests.keys().filter(|k| !world.quests.contains_key(*k)) {
            ops.push(WriteOp::Delete { pk: "QUESTS".into(), sk: id.clone() });
        }
        for (id, x) in &world.exchanges {
            let doc = serde_json::to_string(x).map_err(other)?;
            match base.exchanges.get(id) {
                None => ops.push(WriteOp::Put { item: KvItem::new("EXCHANGES", id.clone()).with("doc", doc).with("v", "1"), cond: Cond::NotExists }),
                Some((old, v)) if *old != doc => ops.push(WriteOp::Put { item: KvItem::new("EXCHANGES", id.clone()).with("doc", doc).with("v", (v + 1).to_string()), cond: Cond::AttrEq("v".into(), v.to_string()) }),
                _ => {}
            }
        }
        for id in base.exchanges.keys().filter(|k| !world.exchanges.contains_key(*k)) {
            ops.push(WriteOp::Delete { pk: "EXCHANGES".into(), sk: id.clone() });
        }

        // the idempotency ledger: a key can be written once, ever
        for key in world.ledger.difference(&base.ledger) {
            let (pk, sk) = ledger_loc(key);
            ops.push(WriteOp::Put { item: KvItem::new(pk, sk).with("at", now.to_string()), cond: Cond::NotExists });
            stats.ledger += 1;
        }
        for key in base.ledger.difference(&world.ledger) {
            let (pk, sk) = ledger_loc(key);
            ops.push(WriteOp::Delete { pk, sk });
        }

        // serial numbers: unique by construction
        for (serial, agent) in world.serials.iter().filter(|(s, _)| !base.serials.contains(*s)) {
            if !world.strandlings.contains_key(agent) || base.creatures.contains_key(agent) {
                continue; // only serials of creatures created by this request
            }
            ops.push(WriteOp::Put { item: KvItem::new("SERIALS", serial.clone()).with("agent", agent.clone()), cond: Cond::NotExists });
        }

        // configuration
        let cfg = Self::config_json(world);
        let cfg_item = |v: i64| KvItem::new("CONFIG", "META").with("config", serde_json::to_string(&world.config).unwrap_or_default()).with("demo_mode", world.demo_mode.to_string()).with("v", v.to_string());
        let default_cfg = { let mut w = World::default(); w.demo_mode = self.default_demo_mode; Self::config_json(&w) };
        match &base.config {
            None if cfg != default_cfg => ops.push(WriteOp::Put { item: cfg_item(1), cond: Cond::NotExists }),
            Some((old, v)) if *old != cfg => ops.push(WriteOp::Put { item: cfg_item(v + 1), cond: Cond::AttrEq("v".into(), v.to_string()) }),
            _ => {}
        }

        stats.ops = ops.len();
        if !ops.is_empty() {
            if ops.len() > 100 {
                return Err(StoreError::Other(format!("commit has {} operations (DynamoDB limit 100)", ops.len())));
            }
            self.kv.transact(ops).await?;
        }

        // append-only rows after the state is safe: events, audit, counters
        let mut rows = vec![];
        for ev in world.events.iter().filter(|e| e.seq > base.seq_start) {
            let doc = serde_json::to_string(ev).map_err(other)?;
            rows.push(KvItem::new(format!("EVENT#{}", hour_key(ev.ts)), format!("{:020}", ev.seq)).with("doc", doc).with("ttl", (ev.ts / 1000 + EVENT_TTL_S).to_string()));
            stats.events += 1;
        }
        for a in world.audit.iter().filter(|a| a.seq > base.audit_start) {
            let doc = serde_json::to_string(a).map_err(other)?;
            rows.push(KvItem::new(format!("AUDIT#{}", day_key(a.ts)), format!("{:020}", a.seq)).with("doc", doc).with("ttl", (a.ts / 1000 + AUDIT_TTL_S).to_string()));
        }
        if !rows.is_empty() {
            self.kv.put_many(rows).await?;
        }
        let hour = hour_key(now);
        for (agent, dq) in &world.inference_device {
            let before = base.infer.get(agent).copied().unwrap_or(0);
            if dq.len() > before {
                self.kv.add_counter(&format!("INFER#{agent}#{hour}"), "META", (dq.len() - before) as i64, Some(now / 1000 + 7200)).await?;
            }
        }
        if world.inference_global.len() > base.infer_global {
            self.kv.add_counter(&format!("INFERG#{}", minute_key(now)), "META", (world.inference_global.len() - base.infer_global) as i64, Some(now / 1000 + 600)).await?;
        }
        Ok(stats)
    }
}

#[derive(Debug, Default, Clone)]
pub struct CommitStats {
    pub ops: usize,
    pub creatures: usize,
    pub ledger: usize,
    pub events: usize,
}
