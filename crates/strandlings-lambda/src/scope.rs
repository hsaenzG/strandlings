//! Which entities does a request need in memory? Derived from the route and body alone, before the engine runs.

use serde_json::Value;

use crate::store::Scope;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(String::from)
}

/// `None` means the route cannot be served on Lambda (long-lived connections).
pub fn scope_for(method: &str, path: &str, body: &Value) -> Option<Scope> {
    let segs: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
    let post = method != "GET" && method != "HEAD" && method != "OPTIONS";
    let mut sc = Scope::default();
    match segs.as_slice() {
        ["api", "stream"] => return None,
        ["api", "state"] => {
            sc.all_creatures = true;
            sc.quests = true;
            sc.events = 120;
        }
        ["api", "public", pid, ..] | ["p", pid] => {
            sc.public_id = Some((*pid).to_string());
            sc.friends = true;
            sc.quests = true;
        }
        ["api", "device", id, rest @ ..] => {
            sc.agents.insert((*id).to_string());
            sc.reserve = post;
            sc.ledger = post;
            match rest {
                ["activate"] => sc.counters = true,
                ["runner", "open"] => sc.counters = true, // may call the model: counts against the inference budget
                ["state"] => {
                    sc.quests = true;
                    sc.friends = true;
                }
                ["quest", qid, ..] => {
                    sc.quests = true;
                    sc.quest_id = Some((*qid).to_string());
                }
                ["events"] => {
                    if let Some(o) = body.get("payload").and_then(|p| s(p, "other_id")) {
                        sc.agents.insert(o);
                    }
                }
                _ => {}
            }
        }
        ["api", "owner", id, rest @ ..] => {
            sc.agents.insert((*id).to_string());
            sc.reserve = post;
            sc.ledger = post;
            match rest {
                ["card", ..] => {
                    sc.friends = true;
                    sc.quests = true;
                }
                ["exchange", xid, ..] => {
                    sc.exchanges = true;
                    sc.exchange_id = Some((*xid).to_string());
                }
                ["runner"] => sc.counters = true,
                _ => {}
            }
        }
        ["api", "admin", rest @ ..] => {
            sc.reserve = true; // failed logins and every admin action are audited
            match rest {
                ["devices"] if post => {
                    sc.serials = true;
                    sc.ledger = true;
                    if let Some(id) = s(body, "agent_id") {
                        sc.agents.insert(id);
                    }
                }
                ["devices"] => sc.all_creatures = true,
                ["devices", id, action] => {
                    sc.agents.insert((*id).to_string());
                    sc.ledger = true;
                    match *action {
                        "activate" | "ambient" | "runner" => sc.counters = true,
                        "reset" => {
                            sc.all_creatures = true;
                            sc.quests = true;
                            sc.exchanges = true;
                        }
                        _ => {}
                    }
                }
                ["proximity"] => {
                    sc.ledger = true;
                    sc.counters = true;
                    for k in ["a", "b"] {
                        if let Some(id) = s(body, k) {
                            sc.agents.insert(id);
                        }
                    }
                }
                ["quests", "trigger"] => {
                    sc.ledger = true;
                    sc.counters = true;
                    sc.quests = true;
                    for k in ["a", "b"] {
                        if let Some(id) = s(body, k) {
                            sc.agents.insert(id);
                        }
                    }
                }
                ["quests", qid, "autoplay"] => {
                    sc.ledger = true;
                    sc.quests = true;
                    sc.quest_id = Some((*qid).to_string());
                }
                ["config"] if post => {
                    sc.all_creatures = true; // the new policy is queued for every badge
                }
                ["audit"] => sc.audit = 200,
                _ => {}
            }
        }
        _ => {}
    }
    Some(sc)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn device_routes_load_only_their_creature() {
        let sc = scope_for("GET", "/api/device/byte-001/commands", &json!(null)).unwrap();
        assert_eq!(sc.agents.iter().collect::<Vec<_>>(), vec!["byte-001"]);
        assert!(!sc.reserve && !sc.ledger && !sc.all_creatures && !sc.quests);
        let sc = scope_for("POST", "/api/device/byte-001/ack", &json!({"seq": 1})).unwrap();
        assert!(sc.reserve && sc.ledger);
    }

    #[test]
    fn quest_routes_load_quests_and_participants() {
        let sc = scope_for("POST", "/api/device/byte-001/quest/q-1/submit", &json!({})).unwrap();
        assert!(sc.quests && sc.quest_id.as_deref() == Some("q-1"));
        let sc = scope_for("POST", "/api/admin/quests/trigger", &json!({"a": "x-1", "b": "y-1"})).unwrap();
        assert!(sc.agents.contains("x-1") && sc.agents.contains("y-1") && sc.counters && sc.quests);
    }

    #[test]
    fn registration_loads_serials_and_dashboard_loads_everyone() {
        let sc = scope_for("POST", "/api/admin/devices", &json!({"agent_id": "new-1"})).unwrap();
        assert!(sc.serials && sc.agents.contains("new-1") && sc.reserve);
        let sc = scope_for("GET", "/api/state", &json!(null)).unwrap();
        assert!(sc.all_creatures && sc.quests && sc.events == 120 && !sc.reserve);
    }

    #[test]
    fn proximity_events_also_load_the_other_creature() {
        let sc = scope_for("POST", "/api/device/a-1/events", &json!({"payload": {"other_id": "b-1"}})).unwrap();
        assert!(sc.agents.contains("a-1") && sc.agents.contains("b-1"));
    }

    #[test]
    fn public_routes_resolve_the_public_id_and_friends() {
        let sc = scope_for("GET", "/api/public/pabc/card/square.png", &json!(null)).unwrap();
        assert_eq!(sc.public_id.as_deref(), Some("pabc"));
        assert!(sc.friends && sc.quests && !sc.reserve);
    }

    #[test]
    fn long_lived_routes_are_not_served() {
        assert!(scope_for("GET", "/api/stream", &json!(null)).is_none());
    }

    #[test]
    fn every_admin_route_reserves_audit_numbers() {
        for (m, p) in [("GET", "/api/admin/devices"), ("POST", "/api/admin/config"), ("GET", "/api/admin/audit"), ("POST", "/api/admin/demo-mode")] {
            assert!(scope_for(m, p, &json!({})).unwrap().reserve, "{m} {p}");
        }
    }
}
