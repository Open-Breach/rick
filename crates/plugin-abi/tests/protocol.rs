//! The committed list of everything the C interface ever promised, and the
//! test that the code still keeps it.
//!
//! `protocol.txt` has a section for each protocol. A section is written once
//! and never changed: what the code says of an earlier protocol must be what
//! the list says. After a protocol was added to the code, this writes its
//! section:
//!
//! ```text
//! RICK_WRITE_PROTOCOL=1 cargo test -p plugin-abi --test protocol
//! ```

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;

use plugin_abi::contract::{
    BATCH, CALLS, ENTRY_POINT, ENUMERATIONS, FLAGS, JOB_RUN, Key, Kind, MARKS, PROGRESS_EVENT,
    PROTOCOL, PROTOCOL_MIN, RECORDS, Type, Unknown,
};
use plugin_abi::raw::{FUNCTIONS, How, STRUCTURES};

fn ty(of: &Type) -> String {
    match of {
        Type::Bool => "bool".into(),
        Type::Uint => "uint".into(),
        Type::Int => "int".into(),
        Type::Float => "float".into(),
        Type::Text => "text".into(),
        Type::Bytes => "bytes".into(),
        Type::Path => "path".into(),
        Type::Time => "time".into(),
        Type::Location => "location".into(),
        Type::Handle => "handle".into(),
        Type::Buffer => "buffer".into(),
        Type::Name(of) => format!("text of {}", of.name),
        Type::Flags(of) => format!("uint of {}", of.name),
        Type::Structure(shape) => format!("structure {}", shape.name),
        Type::Structures(shape) => format!("structures {}", shape.name),
        Type::List(of) => format!("list of {}", ty(of)),
        Type::Record(of) => format!("record {}", of.name),
    }
}

fn keys(lines: &mut Vec<(u32, String)>, of: &str, part: &str, keys: &[Key]) {
    for key in keys {
        let mut line = format!("{of} {part} {}: {}", key.name, ty(&key.ty));
        line.push_str(if key.needed { "" } else { ", optional" });
        for mark in MARKS.bits {
            if key.marks & mark.number != 0 {
                let _ = write!(line, ", {}", mark.name);
            }
        }
        lines.push((key.since, line));
    }
}

/// Everything, each line with the protocol that brought it.
fn lines() -> Vec<(u32, String)> {
    let mut lines = vec![
        (1, format!("entry point {ENTRY_POINT}")),
        (1, format!("at most {BATCH} entries in a batch")),
    ];
    for (name, signature, since) in FUNCTIONS {
        // The spaces the compiler puts there are its own affair.
        let signature = signature.split_whitespace().collect::<Vec<_>>().join(" ");
        let signature = signature.replace(" :", ":").replace(", )", ")");
        lines.push((*since, format!("function {name} {signature}")));
    }
    for (shape, _, align) in STRUCTURES {
        let how = match shape.how {
            How::Frozen => "never changes",
            How::Alone => "begins with its size",
            How::Element => "in arrays",
        };
        let name = shape.name;
        lines.push((
            shape.since(),
            format!("structure {name}, {how}, align {align}"),
        ));
        for field in shape.fields {
            let line = format!(
                "structure {name} at {}: {} {}, {} bytes",
                field.offset, field.name, field.ty, field.size
            );
            lines.push((field.since, line));
        }
        let mut last = 0;
        for protocol in 1..=PROTOCOL {
            let size = shape.size_in(protocol);
            if size != last {
                lines.push((protocol, format!("structure {name} takes {size} bytes")));
                last = size;
            }
        }
    }
    for of in ENUMERATIONS {
        let unknown = match of.unknown {
            Unknown::Reads(other) => format!("an unknown one reads as {other}"),
            Unknown::Refused => "an unknown one is refused".to_owned(),
            Unknown::PassedOver => "an unknown one is passed over".to_owned(),
        };
        let since = of.variants[0].since;
        lines.push((since, format!("enumeration {}: {unknown}", of.name)));
        for v in of.variants {
            lines.push((
                v.since,
                format!("enumeration {} {} {}", of.name, v.number, v.name),
            ));
        }
    }
    for of in FLAGS {
        for bit in of.bits {
            lines.push((
                bit.since,
                format!("flags {} {} {}", of.name, bit.number, bit.name),
            ));
        }
    }
    for of in RECORDS {
        keys(&mut lines, &format!("record {}", of.name), "has", of.keys);
    }
    keys(&mut lines, "event progress", "has", PROGRESS_EVENT);
    for call in CALLS {
        let kind = match (call.kind, call.stream) {
            (Kind::Immediate, _) => "answers at once",
            (Kind::Blocking, _) => "answers when it is done, from a worker",
            (Kind::Started, false) => "is started",
            (Kind::Started, true) => "is started, and its items wait for credit",
        };
        let name = format!("call {}", call.name);
        lines.push((call.since, format!("{name} {kind}")));
        keys(&mut lines, &name, "takes", call.takes);
        keys(&mut lines, &name, "gives", call.gives);
        keys(&mut lines, &name, "sends", call.items);
        keys(&mut lines, &name, "ends with", call.ends);
    }
    lines
}

fn listed(through: u32) -> String {
    let lines = lines();
    let mut list = String::new();
    for protocol in 1..=through {
        let _ = writeln!(list, "protocol {protocol}");
        for (_, line) in lines.iter().filter(|(since, _)| *since == protocol) {
            let _ = writeln!(list, "  {line}");
        }
    }
    list
}

#[test]
fn what_was_promised_is_kept() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("protocol.txt");
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    let committed = committed.replace("\r\n", "\n");
    let sections = committed.lines().filter(|l| l.starts_with("protocol "));
    let known = u32::try_from(sections.count()).unwrap();
    // Checked before anything is written: a section that is there stays.
    let kept = listed(known.min(PROTOCOL));
    for (line, (was, is)) in committed.lines().zip(kept.lines()).enumerate() {
        assert_eq!(was, is, "protocol.txt:{} changed", line + 1);
    }
    assert_eq!(committed, kept, "something came or went without a protocol");
    if std::env::var_os("RICK_WRITE_PROTOCOL").is_some() {
        std::fs::write(&path, listed(PROTOCOL)).unwrap();
    } else {
        assert_eq!(known, PROTOCOL, "protocol.txt has no section for it yet");
    }
}

#[test]
fn nothing_is_there_twice_or_too_early() {
    let once = |of: &str, names: Vec<String>| {
        let count = names.len();
        let distinct: HashSet<_> = names.into_iter().collect();
        assert_eq!(distinct.len(), count, "{of} says something twice");
    };
    const { assert!(PROTOCOL_MIN <= PROTOCOL) };
    for (since, line) in lines() {
        assert!((1..=PROTOCOL).contains(&since), "{line}");
    }
    once(
        "the list",
        lines().into_iter().map(|(_, line)| line).collect(),
    );
    for of in ENUMERATIONS {
        once(of.name, of.variants.iter().map(|v| v.name.into()).collect());
        once(
            of.name,
            of.variants.iter().map(|v| v.number.to_string()).collect(),
        );
        assert!(of.variants.iter().all(|v| v.number != 0), "{}", of.name);
        if let Unknown::Reads(other) = of.unknown {
            // Whoever has the enumeration has to know what to read.
            let other = of.variants.iter().find(|v| v.name == other).unwrap();
            assert_eq!(other.since, of.variants[0].since, "{}", of.name);
        }
    }
    for of in FLAGS {
        once(of.name, of.bits.iter().map(|v| v.name.into()).collect());
        once(
            of.name,
            of.bits.iter().map(|v| v.number.to_string()).collect(),
        );
        assert!(of.bits.iter().all(|v| v.number.is_power_of_two()));
    }
    // What came later than its call or its record cannot be needed: the
    // older sides do not send it.
    let later = |of: &str, since: u32, keys: &[Key]| {
        once(of, keys.iter().map(|k| k.name.into()).collect());
        for key in keys {
            assert!(key.since == since || !key.needed, "{of}: {}", key.name);
        }
    };
    for of in RECORDS {
        later(of.name, of.keys[0].since, of.keys);
    }
    for call in CALLS {
        assert!(!call.stream || call.kind == Kind::Started, "{}", call.name);
        // Items nobody asked for are few: a job waits for the answer to its
        // questions.
        let few = !call.gives.is_empty() || call.name == JOB_RUN.name;
        assert!(call.stream || call.items.is_empty() || few);
        for keys in [call.takes, call.gives, call.items, call.ends] {
            later(call.name, call.since, keys);
        }
    }
}
