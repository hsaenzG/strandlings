//! A tiny key-value port over DynamoDB: just what the store needs (get, query, conditional transactions, atomic counters).
//! `DynamoKv` talks to AWS; `MemKv` is an in-memory twin with the same condition semantics, used by the tests.

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;

/// Attribute names stored as DynamoDB numbers; everything else is a string.
pub const NUMERIC_ATTRS: [&str; 4] = ["v", "ttl", "n", "cmd_seq"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KvItem {
    pub pk: String,
    pub sk: String,
    pub attrs: BTreeMap<String, String>,
}

impl KvItem {
    pub fn new(pk: impl Into<String>, sk: impl Into<String>) -> Self {
        Self { pk: pk.into(), sk: sk.into(), attrs: BTreeMap::new() }
    }
    pub fn with(mut self, k: &str, v: impl Into<String>) -> Self {
        self.attrs.insert(k.to_string(), v.into());
        self
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.attrs.get(k).map(String::as_str)
    }
    pub fn num(&self, k: &str) -> i64 {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub enum Cond {
    None,
    NotExists,
    /// `attr = value` (used for the optimistic-concurrency version `v`).
    AttrEq(String, String),
}

#[derive(Clone, Debug)]
pub enum WriteOp {
    Put { item: KvItem, cond: Cond },
    /// Sets attributes on an existing item (creating it is an error when `cond` is `AttrEq`).
    Update { pk: String, sk: String, set: Vec<(String, String)>, cond: Cond },
    Delete { pk: String, sk: String },
}

#[derive(Debug)]
pub enum KvError {
    /// A condition failed or another transaction touched the same item: reload and retry.
    Conflict(String),
    Other(String),
}

impl std::fmt::Display for KvError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KvError::Conflict(m) => write!(f, "conflict: {m}"),
            KvError::Other(m) => write!(f, "{m}"),
        }
    }
}

pub type KvResult<T> = Result<T, KvError>;

#[async_trait]
pub trait Kv: Send + Sync {
    async fn get(&self, pk: &str, sk: &str) -> KvResult<Option<KvItem>>;
    /// Items of one partition, ordered by sort key. `prefix` filters the sort key, `reverse` newest-first.
    async fn query(&self, pk: &str, prefix: Option<&str>, limit: Option<usize>, reverse: bool) -> KvResult<Vec<KvItem>>;
    /// Items of the `gsi1` partition `gsi1pk` whose `gsi1sk <= lte` (all when `None`), ordered by `gsi1sk`.
    async fn query_gsi(&self, gsi1pk: &str, lte: Option<&str>) -> KvResult<Vec<KvItem>>;
    /// All-or-nothing, at most 100 operations.
    async fn transact(&self, ops: Vec<WriteOp>) -> KvResult<()>;
    /// Unconditional batch write (events, audit rows).
    async fn put_many(&self, items: Vec<KvItem>) -> KvResult<()>;
    /// Atomic `ADD n by`, returns the new value. Creates the item with `ttl` when missing.
    async fn add_counter(&self, pk: &str, sk: &str, by: i64, ttl: Option<i64>) -> KvResult<i64>;
    /// Single conditional update; false when the condition did not hold.
    async fn update_if(&self, pk: &str, sk: &str, set: Vec<(String, String)>, cond: Cond) -> KvResult<bool>;
    /// Single conditional put; false when the item already existed.
    async fn put_if_absent(&self, item: KvItem) -> KvResult<bool>;
}

// ====================================================================== memory twin

#[derive(Default)]
pub struct MemKv {
    items: Mutex<BTreeMap<(String, String), BTreeMap<String, String>>>,
    /// Test hook: fail the next `transact` with a conflict this many times.
    pub inject_conflicts: Mutex<u32>,
}

impl MemKv {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.items.lock().map(|m| m.len()).unwrap_or(0)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<(String, String), BTreeMap<String, String>>> {
        self.items.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn check(map: &BTreeMap<(String, String), BTreeMap<String, String>>, pk: &str, sk: &str, cond: &Cond) -> bool {
        let cur = map.get(&(pk.to_string(), sk.to_string()));
        match cond {
            Cond::None => true,
            Cond::NotExists => cur.is_none(),
            Cond::AttrEq(a, v) => cur.and_then(|m| m.get(a)).is_some_and(|x| x == v),
        }
    }
}

#[async_trait]
impl Kv for MemKv {
    async fn get(&self, pk: &str, sk: &str) -> KvResult<Option<KvItem>> {
        tokio::task::yield_now().await;
        Ok(self.lock().get(&(pk.to_string(), sk.to_string())).map(|a| KvItem { pk: pk.into(), sk: sk.into(), attrs: a.clone() }))
    }

    async fn query(&self, pk: &str, prefix: Option<&str>, limit: Option<usize>, reverse: bool) -> KvResult<Vec<KvItem>> {
        tokio::task::yield_now().await;
        let m = self.lock();
        let mut out: Vec<KvItem> = m
            .iter()
            .filter(|((p, s), _)| p == pk && prefix.is_none_or(|x| s.starts_with(x)))
            .map(|((p, s), a)| KvItem { pk: p.clone(), sk: s.clone(), attrs: a.clone() })
            .collect();
        if reverse {
            out.reverse();
        }
        if let Some(l) = limit {
            out.truncate(l);
        }
        Ok(out)
    }

    async fn query_gsi(&self, gsi1pk: &str, lte: Option<&str>) -> KvResult<Vec<KvItem>> {
        tokio::task::yield_now().await;
        let m = self.lock();
        let mut out: Vec<KvItem> = m
            .iter()
            .filter(|(_, a)| a.get("gsi1pk").is_some_and(|x| x == gsi1pk) && lte.is_none_or(|l| a.get("gsi1sk").is_some_and(|s| s.as_str() <= l)))
            .map(|((p, s), a)| KvItem { pk: p.clone(), sk: s.clone(), attrs: a.clone() })
            .collect();
        out.sort_by(|a, b| a.get("gsi1sk").cmp(&b.get("gsi1sk")));
        Ok(out)
    }

    async fn transact(&self, ops: Vec<WriteOp>) -> KvResult<()> {
        tokio::task::yield_now().await;
        if ops.len() > 100 {
            return Err(KvError::Other(format!("transaction has {} operations (limit 100)", ops.len())));
        }
        {
            let mut inj = self.inject_conflicts.lock().unwrap_or_else(|p| p.into_inner());
            if *inj > 0 {
                *inj -= 1;
                return Err(KvError::Conflict("injected".into()));
            }
        }
        let mut m = self.lock();
        for op in &ops {
            let ok = match op {
                WriteOp::Put { item, cond } => Self::check(&m, &item.pk, &item.sk, cond),
                WriteOp::Update { pk, sk, cond, .. } => Self::check(&m, pk, sk, cond),
                WriteOp::Delete { .. } => true,
            };
            if !ok {
                return Err(KvError::Conflict(format!("condition failed on {op:?}").chars().take(160).collect()));
            }
        }
        for op in ops {
            match op {
                WriteOp::Put { item, .. } => {
                    m.insert((item.pk, item.sk), item.attrs);
                }
                WriteOp::Update { pk, sk, set, .. } => {
                    let e = m.entry((pk, sk)).or_default();
                    for (k, v) in set {
                        e.insert(k, v);
                    }
                }
                WriteOp::Delete { pk, sk } => {
                    m.remove(&(pk, sk));
                }
            }
        }
        Ok(())
    }

    async fn put_many(&self, items: Vec<KvItem>) -> KvResult<()> {
        tokio::task::yield_now().await;
        let mut m = self.lock();
        for i in items {
            m.insert((i.pk, i.sk), i.attrs);
        }
        Ok(())
    }

    async fn add_counter(&self, pk: &str, sk: &str, by: i64, ttl: Option<i64>) -> KvResult<i64> {
        tokio::task::yield_now().await;
        let mut m = self.lock();
        let e = m.entry((pk.to_string(), sk.to_string())).or_default();
        let n = e.get("n").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) + by;
        e.insert("n".into(), n.to_string());
        if let Some(t) = ttl {
            e.insert("ttl".into(), t.to_string());
        }
        Ok(n)
    }

    async fn update_if(&self, pk: &str, sk: &str, set: Vec<(String, String)>, cond: Cond) -> KvResult<bool> {
        tokio::task::yield_now().await;
        let mut m = self.lock();
        if !Self::check(&m, pk, sk, &cond) {
            return Ok(false);
        }
        let e = m.entry((pk.to_string(), sk.to_string())).or_default();
        for (k, v) in set {
            e.insert(k, v);
        }
        Ok(true)
    }

    async fn put_if_absent(&self, item: KvItem) -> KvResult<bool> {
        tokio::task::yield_now().await;
        let mut m = self.lock();
        if m.contains_key(&(item.pk.clone(), item.sk.clone())) {
            return Ok(false);
        }
        m.insert((item.pk, item.sk), item.attrs);
        Ok(true)
    }
}

// ====================================================================== DynamoDB

pub use dynamo::DynamoKv;

mod dynamo {
    use std::collections::HashMap;

    use async_trait::async_trait;
    use aws_sdk_dynamodb::error::SdkError;
    use aws_sdk_dynamodb::types::{AttributeValue, Delete, Put, TransactWriteItem, Update, WriteRequest, PutRequest};
    use aws_sdk_dynamodb::Client;

    use super::{Cond, Kv, KvError, KvItem, KvResult, WriteOp, NUMERIC_ATTRS};

    pub struct DynamoKv {
        client: Client,
        table: String,
    }

    impl DynamoKv {
        pub fn new(client: Client, table: impl Into<String>) -> Self {
            Self { client, table: table.into() }
        }
    }

    fn av(name: &str, v: &str) -> AttributeValue {
        if NUMERIC_ATTRS.contains(&name) { AttributeValue::N(v.to_string()) } else { AttributeValue::S(v.to_string()) }
    }

    fn to_map(i: &KvItem) -> HashMap<String, AttributeValue> {
        let mut m: HashMap<String, AttributeValue> = i.attrs.iter().map(|(k, v)| (k.clone(), av(k, v))).collect();
        m.insert("pk".into(), AttributeValue::S(i.pk.clone()));
        m.insert("sk".into(), AttributeValue::S(i.sk.clone()));
        m
    }

    fn from_map(m: &HashMap<String, AttributeValue>) -> KvItem {
        let mut item = KvItem::default();
        for (k, v) in m {
            let s = match v {
                AttributeValue::S(s) => s.clone(),
                AttributeValue::N(n) => n.clone(),
                _ => continue,
            };
            match k.as_str() {
                "pk" => item.pk = s,
                "sk" => item.sk = s,
                _ => {
                    item.attrs.insert(k.clone(), s);
                }
            }
        }
        item
    }

    fn other<E: std::fmt::Debug>(e: SdkError<E>) -> KvError {
        KvError::Other(format!("{e:?}").chars().take(400).collect())
    }

    fn cond_expr(cond: &Cond) -> Option<(String, HashMap<String, String>, HashMap<String, AttributeValue>)> {
        match cond {
            Cond::None => None,
            Cond::NotExists => Some(("attribute_not_exists(pk)".into(), HashMap::new(), HashMap::new())),
            Cond::AttrEq(a, v) => Some((
                "#ca = :cv".into(),
                HashMap::from([("#ca".to_string(), a.clone())]),
                HashMap::from([(":cv".to_string(), av(a, v))]),
            )),
        }
    }

    fn is_conflict<E: std::fmt::Debug>(e: &SdkError<E>) -> bool {
        let s = format!("{e:?}");
        s.contains("ConditionalCheckFailed") || s.contains("TransactionConflict") || s.contains("TransactionCanceled")
    }

    #[async_trait]
    impl Kv for DynamoKv {
        async fn get(&self, pk: &str, sk: &str) -> KvResult<Option<KvItem>> {
            let r = self
                .client
                .get_item()
                .table_name(&self.table)
                .key("pk", AttributeValue::S(pk.into()))
                .key("sk", AttributeValue::S(sk.into()))
                .consistent_read(true)
                .send()
                .await
                .map_err(other)?;
            Ok(r.item().map(from_map))
        }

        async fn query(&self, pk: &str, prefix: Option<&str>, limit: Option<usize>, reverse: bool) -> KvResult<Vec<KvItem>> {
            let mut out = vec![];
            let mut start = None;
            loop {
                let mut q = self.client.query().table_name(&self.table).consistent_read(true).scan_index_forward(!reverse).expression_attribute_values(":p", AttributeValue::S(pk.into()));
                q = match prefix {
                    Some(x) => q.key_condition_expression("pk = :p AND begins_with(sk, :s)").expression_attribute_values(":s", AttributeValue::S(x.into())),
                    None => q.key_condition_expression("pk = :p"),
                };
                if let Some(l) = limit {
                    q = q.limit((l - out.len()) as i32);
                }
                let r = q.set_exclusive_start_key(start).send().await.map_err(other)?;
                out.extend(r.items().iter().map(from_map));
                start = r.last_evaluated_key().cloned();
                if start.is_none() || limit.is_some_and(|l| out.len() >= l) {
                    break;
                }
            }
            Ok(out)
        }

        async fn query_gsi(&self, gsi1pk: &str, lte: Option<&str>) -> KvResult<Vec<KvItem>> {
            let mut out = vec![];
            let mut start = None;
            loop {
                let mut q = self.client.query().table_name(&self.table).index_name("gsi1").expression_attribute_values(":p", AttributeValue::S(gsi1pk.into()));
                q = match lte {
                    Some(l) => q.key_condition_expression("gsi1pk = :p AND gsi1sk <= :l").expression_attribute_values(":l", AttributeValue::S(l.into())),
                    None => q.key_condition_expression("gsi1pk = :p"),
                };
                let r = q.set_exclusive_start_key(start).send().await.map_err(other)?;
                out.extend(r.items().iter().map(from_map));
                start = r.last_evaluated_key().cloned();
                if start.is_none() {
                    break;
                }
            }
            Ok(out)
        }

        async fn transact(&self, ops: Vec<WriteOp>) -> KvResult<()> {
            if ops.is_empty() {
                return Ok(());
            }
            if ops.len() > 100 {
                return Err(KvError::Other(format!("transaction has {} operations (limit 100)", ops.len())));
            }
            let mut items = vec![];
            for op in ops {
                let item = match op {
                    WriteOp::Put { item, cond } => {
                        let mut p = Put::builder().table_name(&self.table).set_item(Some(to_map(&item)));
                        if let Some((e, names, values)) = cond_expr(&cond) {
                            p = p.condition_expression(e);
                            for (k, v) in names {
                                p = p.expression_attribute_names(k, v);
                            }
                            for (k, v) in values {
                                p = p.expression_attribute_values(k, v);
                            }
                        }
                        TransactWriteItem::builder().put(p.build().map_err(|e| KvError::Other(e.to_string()))?).build()
                    }
                    WriteOp::Update { pk, sk, set, cond } => {
                        let mut names: HashMap<String, String> = HashMap::new();
                        let mut values: HashMap<String, AttributeValue> = HashMap::new();
                        let mut clauses = vec![];
                        for (i, (k, v)) in set.iter().enumerate() {
                            names.insert(format!("#s{i}"), k.clone());
                            values.insert(format!(":s{i}"), av(k, v));
                            clauses.push(format!("#s{i} = :s{i}"));
                        }
                        let mut u = Update::builder()
                            .table_name(&self.table)
                            .key("pk", AttributeValue::S(pk))
                            .key("sk", AttributeValue::S(sk))
                            .update_expression(format!("SET {}", clauses.join(", ")));
                        if let Some((e, n2, v2)) = cond_expr(&cond) {
                            u = u.condition_expression(e);
                            names.extend(n2);
                            values.extend(v2);
                        }
                        for (k, v) in names {
                            u = u.expression_attribute_names(k, v);
                        }
                        for (k, v) in values {
                            u = u.expression_attribute_values(k, v);
                        }
                        TransactWriteItem::builder().update(u.build().map_err(|e| KvError::Other(e.to_string()))?).build()
                    }
                    WriteOp::Delete { pk, sk } => TransactWriteItem::builder()
                        .delete(Delete::builder().table_name(&self.table).key("pk", AttributeValue::S(pk)).key("sk", AttributeValue::S(sk)).build().map_err(|e| KvError::Other(e.to_string()))?)
                        .build(),
                };
                items.push(item);
            }
            match self.client.transact_write_items().set_transact_items(Some(items)).send().await {
                Ok(_) => Ok(()),
                Err(e) if is_conflict(&e) => Err(KvError::Conflict(format!("{e:?}").chars().take(200).collect())),
                Err(e) => Err(other(e)),
            }
        }

        async fn put_many(&self, items: Vec<KvItem>) -> KvResult<()> {
            for chunk in items.chunks(25) {
                let mut reqs: Vec<WriteRequest> = chunk.iter().map(|i| WriteRequest::builder().put_request(PutRequest::builder().set_item(Some(to_map(i))).build().expect("item set")).build()).collect();
                for attempt in 0..5 {
                    let r = self.client.batch_write_item().request_items(&self.table, reqs.clone()).send().await.map_err(other)?;
                    match r.unprocessed_items().and_then(|m| m.get(&self.table)) {
                        Some(rest) if !rest.is_empty() => {
                            reqs = rest.clone();
                            tokio::time::sleep(std::time::Duration::from_millis(50 * (attempt + 1))).await;
                        }
                        _ => break,
                    }
                }
            }
            Ok(())
        }

        async fn add_counter(&self, pk: &str, sk: &str, by: i64, ttl: Option<i64>) -> KvResult<i64> {
            let mut u = self
                .client
                .update_item()
                .table_name(&self.table)
                .key("pk", AttributeValue::S(pk.into()))
                .key("sk", AttributeValue::S(sk.into()))
                .expression_attribute_names("#n", "n")
                .expression_attribute_values(":by", AttributeValue::N(by.to_string()))
                .return_values(aws_sdk_dynamodb::types::ReturnValue::UpdatedNew);
            u = match ttl {
                Some(t) => u.update_expression("ADD #n :by SET #t = :t").expression_attribute_names("#t", "ttl").expression_attribute_values(":t", AttributeValue::N(t.to_string())),
                None => u.update_expression("ADD #n :by"),
            };
            let r = u.send().await.map_err(other)?;
            r.attributes().and_then(|a| a.get("n")).and_then(|v| v.as_n().ok()).and_then(|n| n.parse().ok()).ok_or_else(|| KvError::Other("counter did not return a value".into()))
        }

        async fn update_if(&self, pk: &str, sk: &str, set: Vec<(String, String)>, cond: Cond) -> KvResult<bool> {
            match self.transact(vec![WriteOp::Update { pk: pk.into(), sk: sk.into(), set, cond }]).await {
                Ok(()) => Ok(true),
                Err(KvError::Conflict(_)) => Ok(false),
                Err(e) => Err(e),
            }
        }

        async fn put_if_absent(&self, item: KvItem) -> KvResult<bool> {
            match self.transact(vec![WriteOp::Put { item, cond: Cond::NotExists }]).await {
                Ok(()) => Ok(true),
                Err(KvError::Conflict(_)) => Ok(false),
                Err(e) => Err(e),
            }
        }
    }
}
