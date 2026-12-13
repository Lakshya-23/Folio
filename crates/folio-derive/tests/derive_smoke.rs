//! M3 smoke: the hotel scenario from SPEC §7 incl. implicit change, explain, verify.

use folio_derive::{Derive, FactOp, NewFact, Retraction, RuleSpec};
use folio_graph::Graph;
use serde_json::json;

fn engine(name: &str) -> Derive {
    let dir = std::env::temp_dir().join(format!("folio-m3-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let g = Graph::open(&dir.join("g.rl"), 16).unwrap();
    Derive::new(g, None).with_now("2026-06-30T00:00:00.000Z")
}

fn rule(j: serde_json::Value) -> RuleSpec {
    RuleSpec::from_json(&j).unwrap()
}

fn room(res: &str, room: &str, day: u32) -> FactOp {
    FactOp::Assert(NewFact {
        subject: res.into(),
        predicate: "has_room".into(),
        object: Some(room.into()),
        entity_type: Some("Reservation".into()),
        valid_from: Some(format!("2026-06-{day:02}T10:00:00.000Z")),
        ..Default::default()
    })
}

#[test]
fn hotel_scenario() {
    let d = engine("hotel");
    let s = "ses_demo";
    d.add_rule(
        s,
        rule(json!({"name": "rooms_booked", "kind": "count",
        "match": {"entity_type": "Reservation", "predicate": "has_room"},
        "group_by": "subject", "key": "rooms_booked:{subject}"})),
        Some("count rooms"),
        None,
    )
    .unwrap();
    d.add_rule(
        s,
        rule(json!({"name": "free_breakfast", "kind": "expr",
        "inputs": ["rooms_booked:{subject}"], "expr": "rooms_booked >= 3",
        "key": "free_breakfast:{subject}"})),
        Some("Guests with 3+ rooms get free breakfast"),
        None,
    )
    .unwrap();

    let r = d
        .apply(
            s,
            &[
                room("R7", "101", 1),
                room("R7", "102", 2),
                room("R7", "103", 3),
                room("R8", "201", 4),
            ],
        )
        .unwrap();
    println!("{r:?}");
    assert_eq!(d.get(s, "rooms_booked:R7").unwrap(), Some(json!(3)));
    assert_eq!(d.get(s, "free_breakfast:R7").unwrap(), Some(json!(true)));
    assert_eq!(d.get(s, "free_breakfast:R8").unwrap(), Some(json!(false)));

    // Implicit change: a cancellation never mentions breakfast, but flips it.
    let r = d
        .apply(
            s,
            &[FactOp::Retract(Retraction {
                subject: "R7".into(),
                predicate: "has_room".into(),
                object: Some("102".into()),
                valid_from: Some("2026-06-10T09:00:00.000Z".into()),
                source: None,
            })],
        )
        .unwrap();
    println!("{r:?}");
    assert!(r.stale_marked >= 2, "stale propagated downstream");
    assert_eq!(d.get(s, "rooms_booked:R7").unwrap(), Some(json!(2)));
    assert_eq!(d.get(s, "free_breakfast:R7").unwrap(), Some(json!(false)));

    let ex = d.explain(s, "free_breakfast:R7").unwrap().unwrap();
    println!("{}", serde_json::to_string_pretty(&ex).unwrap());
    assert_eq!(ex["version"], json!(2));
    assert_eq!(ex["inputs"][0]["key"], json!("rooms_booked:R7"));
    assert_eq!(ex["inputs"][0]["inputs"].as_array().unwrap().len(), 2);

    // A rule added after the facts, latest + functional, window, sum.
    d.add_rule(
        s,
        rule(json!({"name": "status", "kind": "latest",
        "match": {"predicate": "status"}, "key": "status:{subject}"})),
        None,
        None,
    )
    .unwrap();
    for (st, day) in [("confirmed", 5), ("cancelled", 20)] {
        d.apply(
            s,
            &[FactOp::Assert(NewFact {
                subject: "R8".into(),
                predicate: "status".into(),
                object: Some(st.into()),
                functional: true,
                valid_from: Some(format!("2026-06-{day:02}T00:00:00.000Z")),
                ..Default::default()
            })],
        )
        .unwrap();
    }
    assert_eq!(d.get(s, "status:R8").unwrap(), Some(json!("cancelled")));
    d.add_rule(
        s,
        rule(
            json!({"name": "recent_rooms", "kind": "window", "agg": "count", "days": 26,
        "match": {"predicate": "has_room"}, "group_by": "none", "key": "recent_rooms"}),
        ),
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        d.get(s, "recent_rooms").unwrap(),
        Some(json!(1)),
        "only R8's room (Jun 4) is inside 26 days"
    );
    d.add_rule(
        s,
        rule(
            json!({"name": "spend", "kind": "sum", "match": {"predicate": "costs"},
        "key": "spend:{subject}"}),
        ),
        None,
        None,
    )
    .unwrap();
    d.apply(
        s,
        &[FactOp::Assert(NewFact {
            subject: "R7".into(),
            predicate: "costs".into(),
            value_num: Some(120.5),
            object: Some("deposit".into()),
            ..Default::default()
        })],
    )
    .unwrap();
    assert_eq!(d.get(s, "spend:R7").unwrap(), Some(json!(120.5)));

    // Cycles and bad specs are rejected, never executed.
    d.add_rule(s, rule(json!({"name": "a", "kind": "expr", "inputs": ["b:{subject}"], "expr": "b + 1", "key": "a:{subject}"}))
        , None, None).unwrap();
    let cyc = d.add_rule(s, rule(json!({"name": "b", "kind": "expr", "inputs": ["a:{subject}"], "expr": "a + 1", "key": "b:{subject}"})), None, None);
    assert!(cyc.is_err(), "cycle rejected");
    assert!(RuleSpec::from_json(&json!({"name": "x", "kind": "expr", "inputs": ["y:{subject}"], "expr": "z > 1", "key": "x:{subject}"})).is_err());

    let mismatches = d.verify(s).unwrap();
    assert!(mismatches.is_empty(), "{mismatches:?}");
}
