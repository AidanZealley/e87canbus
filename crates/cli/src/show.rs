//! Turning what the engine knows into a few lines of text, or JSON.

use std::collections::BTreeMap;

use cancraft_core::can::{Bus, CanId, Payload, TimedFrame};
use cancraft_core::catalogue::{Actions, ByteOrder, Message, Messages};
use cancraft_core::hub::ON_THE_CABLE;
use cancraft_engine::compare::{Change, Comparison, Step, Try};
use cancraft_engine::narrow::{self, Expects, Narrowing};
use cancraft_engine::{
    Author, Connection, Countdown, Dial, Entry, EntryNumber, Investigation, InvestigationInfo,
    Lasted, StandIn, State, Trace, TraceRow, What, now_us,
};
use serde::Serialize;
use serde_json::json;

use crate::args::IdArg;

pub fn json(value: &impl Serialize) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

pub fn status(state: &State, as_json: bool) -> anyhow::Result<()> {
    if as_json {
        return json(&json!({
            "connection": state.connection,
            "refusal": state.refusal,
            "investigation": state.investigation,
            "highlights": state.highlights,
            "stand_in": state.stand_in,
            "person_present": state.attended,
        }));
    }
    println!("Hub            {}", connection(&state.connection));
    if let Connection::Connected { buses, .. } = &state.connection {
        for it in buses {
            println!(
                "{:<14} {:?}, sending {:?}: {} received, {} sent, {} errors, {} lost",
                it.bus.label(),
                it.link,
                it.access,
                it.received,
                it.sent,
                it.errors,
                it.dropped
            );
        }
    }
    match &state.stand_in {
        StandIn::Nobody => {}
        StandIn::Recording(playing) => {
            println!("Playing        {} to the bench", playing.investigation);
        }
        StandIn::FakeCar => println!("Playing        the fake car to the bench"),
    }
    let Some(investigation) = &state.investigation else {
        println!("Investigation  none open");
        return Ok(());
    };
    let info = &investigation.info;
    let until_us = info.ended_us.unwrap_or_else(now_us);
    let minutes = until_us.saturating_sub(info.started_us) / 60_000_000;
    let reopened = match investigation.is_recording() {
        true => "",
        false => ", recorded earlier and reopened",
    };
    println!(
        "Investigation  {:?} for {minutes} min{reopened}: {} entries, {} frames saved, {} lost",
        investigation.info.title,
        investigation.entries.len(),
        investigation.frames,
        investigation.lost
    );
    if !investigation.info.goal.is_empty() {
        println!("Goal           {}", investigation.info.goal);
    }
    if let Some(problem) = &investigation.problem {
        println!("PROBLEM        {problem}");
    }
    for approved in &investigation.approved {
        let every = approved.every_ms.map(|ms| format!(", every {ms} ms"));
        let frame = &approved.frame;
        println!(
            "May send       {}:{}#{}{}",
            frame.bus,
            frame.id,
            frame.data,
            every.unwrap_or_default()
        );
    }
    for ask in investigation.unanswered() {
        println!("Waiting        {}", entry_line(ask, investigation));
    }
    if !state.attended {
        println!("No app is open, so ask the person in your conversation, not with `cancraft ask`");
    }
    Ok(())
}

pub fn connection(connection: &Connection) -> String {
    match connection {
        Connection::Disconnected => "not connected".into(),
        Connection::Connecting {
            address,
            problem: None,
        } if address == ON_THE_CABLE => "no hub is plugged in".into(),
        Connection::Connecting {
            address,
            problem: None,
        } => format!("connecting to {address}"),
        Connection::Connecting {
            address,
            problem: Some(problem),
        } => format!("trying {address} again: {problem}"),
        Connection::Connected { address, hub, .. } => format!("{hub} at {address}"),
    }
}

pub fn trace(
    trace: &Trace,
    state: &State,
    wanted: impl Fn(IdArg) -> bool,
    only_unknown: bool,
    as_json: bool,
) -> anyhow::Result<()> {
    let rows: Vec<(&TraceRow, Option<&Message>)> = trace
        .rows
        .iter()
        .filter(|((bus, id), _)| wanted(IdArg(*bus, *id)))
        .map(|((bus, id), row)| (row, state.messages.get(*bus, *id)))
        .filter(|(_, known)| !only_unknown || known.is_none())
        .collect();
    if as_json {
        let rows: Vec<_> = rows
            .iter()
            .map(|(row, known)| {
                json!({
                    "bus": row.latest.frame.bus,
                    "id": row.latest.frame.id,
                    "data": row.latest.frame.data,
                    "count": row.count,
                    "every_ms": row.every_ms,
                    "name": known.map(|it| &it.name),
                })
            })
            .collect();
        return json(&rows);
    }
    for (row, known) in rows {
        let frame = &row.latest.frame;
        let every = row
            .every_ms
            .map_or(String::new(), |every| format!("{every:.0} ms"));
        println!(
            "{:<11} {:<16} {every:>7}  {}",
            IdArg(frame.bus, frame.id).to_string(),
            frame.data.to_string(),
            meaning(known, &frame.data)
        );
    }
    Ok(())
}

/// A message's name and decoded values, or nothing when it is not known.
fn meaning(known: Option<&Message>, data: &Payload) -> String {
    let Some(message) = known else {
        return String::new();
    };
    let values = message.signals.iter().filter_map(|signal| {
        let decoded = signal.decode(data)?;
        let value = decoded
            .name
            .unwrap_or_else(|| format!("{:.1} {}", decoded.value, signal.unit));
        Some(format!("  {}: {}", signal.name, value.trim_end()))
    });
    std::iter::once(message.name.clone())
        .chain(values)
        .collect()
}

pub fn messages(messages: &Messages) {
    if messages.messages.is_empty() {
        println!("None saved for this car yet.");
    }
    for it in &messages.messages {
        let confidence = format!("{:?}", it.confidence).to_lowercase();
        println!("{} {:<9} {}", IdArg(it.bus, it.id), confidence, it.name);
    }
}

pub fn functions(actions: &Actions) {
    for it in &actions.actions {
        let confidence = format!("{:?}", it.confidence).to_lowercase();
        println!("{} {confidence} {:?}", it.key(), it.action.name);
    }
}

pub fn investigations(investigations: &[InvestigationInfo], as_json: bool) -> anyhow::Result<()> {
    if as_json {
        return json(&investigations);
    }
    for it in investigations {
        let length = match it.ended_us {
            Some(ended) => format!("{} min", (ended - it.started_us) / 60_000_000),
            None => "open or cut short".into(),
        };
        println!("{}  {:?} ({length})", it.name, it.title);
    }
    Ok(())
}

pub fn log(investigation: &Investigation, after: EntryNumber, as_json: bool) -> anyhow::Result<()> {
    let entries: Vec<&Entry> = investigation
        .entries
        .iter()
        .filter(|entry| entry.number > after)
        .collect();
    if as_json {
        return json(&entries);
    }
    for entry in entries {
        println!("{}", entry_line(entry, investigation));
    }
    Ok(())
}

/// Seconds since the investigation started.
fn when(at_us: u64, investigation: &Investigation) -> String {
    if investigation
        .info
        .ended_us
        .is_some_and(|ended_us| at_us > ended_us)
    {
        return "added later".into();
    }
    let since = at_us as f64 - investigation.info.started_us as f64;
    format!("{:+.2}s", since / 1e6)
}

pub fn entry_line(entry: &Entry, investigation: &Investigation) -> String {
    let by = match entry.by {
        Author::Person => "person",
        Author::Agent => "agent",
        Author::Engine => "engine",
    };
    let what = match &entry.what {
        What::Marker { label, ask, lasted } => {
            let lasted = match lasted {
                Lasted::Moment => String::new(),
                Lasted::Ongoing => ", still going".into(),
                Lasted::Until(until) => format!(", {}", seconds(until - entry.at_us)),
            };
            let ask = ask.map(|ask| format!(", try at {ask}"));
            format!("marker {label:?}{lasted}{}", ask.unwrap_or_default())
        }
        What::Moved {
            marker,
            from_us,
            until_us,
        } => {
            let (from, lasted) = (when(*from_us, investigation), seconds(until_us - from_us));
            format!("moved marker {marker} to {from} for {lasted}")
        }
        What::Note { text } => format!("note: {text}"),
        What::Finding { text, ids } => {
            let ids: Vec<_> = ids.iter().map(|it| IdArg(it.0, it.1).to_string()).collect();
            format!("finding: {text} {}", ids.join(" "))
        }
        What::Test { expects, of, why } => {
            let of: Vec<_> = of.iter().map(|entry| entry.to_string()).collect();
            format!("test {} in {}: {why}", expected(*expects), of.join(", "))
        }
        What::Ask {
            text,
            frames,
            action,
            countdown,
            answer,
        } => {
            let countdown = countdown.as_ref().map(led).unwrap_or_default();
            let action = action
                .as_ref()
                .map(|it| format!(" (may a button do {:?}?)", it.action.name));
            let action = action.unwrap_or_default();
            let frames: String = frames
                .iter()
                .map(|it| format!(" {}:{}#{}", it.bus, it.id, it.data))
                .collect();
            let answer = match answer {
                None => "not answered yet".into(),
                Some(answer) => {
                    let yes = if answer.yes { "yes" } else { "no" };
                    format!("{yes} {}", answer.text)
                }
            };
            format!(
                "asked: {text}{countdown}{frames}{action} -> {}",
                answer.trim_end()
            )
        }
    };
    let at = when(entry.at_us, investigation);
    format!("{} {at} {by} {}", entry.number, what.trim_end())
}

/// How the app leads the person through a request.
fn led(plan: &Countdown) -> String {
    let long = seconds(plan.try_us());
    match plan {
        Countdown::Hold { times, .. } => format!(" ({times} times {long}, by countdown)"),
        Countdown::Follow { low, high, .. } => {
            format!(" (following a target between \"{low}\" and \"{high}\" for {long})")
        }
        Countdown::Settings { settings, .. } => {
            let settings: Vec<_> = settings.iter().map(i32::to_string).collect();
            format!(" (settings {} in {long})", settings.join(", "))
        }
    }
}

fn seconds(us: u64) -> String {
    format!("{:.1} s", us as f64 / 1e6)
}

pub fn comparison(
    found: &Comparison,
    tries: &[(EntryNumber, Try)],
    investigation: &Investigation,
    messages: &Messages,
    all: bool,
    as_json: bool,
) -> anyhow::Result<()> {
    if as_json {
        return json(found);
    }
    let list: Vec<String> = tries
        .iter()
        .map(|(number, it)| {
            let at = when(it.from_us, investigation);
            format!("{number} ({at} for {})", seconds(it.until_us - it.from_us))
        })
        .collect();
    println!(
        "Tries: {}. Compared with {} nearby.",
        list.join(", "),
        seconds(found.quiet_us)
    );
    if tries.len() < 3 {
        println!("Three tries make coincidences much less likely.");
    }
    if found.quiet_us < 10_000_000 {
        println!(
            "Too little quiet time to recognise noise. Leave the car alone for 15 s and rerun."
        );
    }
    if found.changes.is_empty() {
        println!("Nothing changed in every try that does not also change by itself.");
    }
    for change in &found.changes {
        print_change(change, messages);
    }
    if all {
        let usual: Vec<_> = found
            .usual
            .iter()
            .map(|it| IdArg(it.0, it.1).to_string())
            .collect();
        println!("Always changing: {}", usual.join(" "));
    } else if !found.usual.is_empty() {
        println!("{} other ids changed as they always do.", found.usual.len());
    }
    Ok(())
}

fn print_change(change: &Change, messages: &Messages) {
    let name = messages
        .get(change.bus, change.id)
        .map_or("unknown", |message| &message.name);
    let elsewhere = match change.elsewhere {
        0 => "never otherwise".into(),
        1 => "once otherwise".into(),
        times => format!("{times} times otherwise"),
    };
    println!("{} {name} ({elsewhere})", IdArg(change.bus, change.id));
    if change.appeared {
        println!("    only sent during the tries");
    }
    for byte in &change.bytes {
        let values: Vec<String> = byte.values.iter().map(step).collect();
        println!(
            "    byte {} mask {:02X}: {}",
            byte.index,
            byte.mask,
            values.join(", ")
        );
    }
}

/// How many are worth reading about one by one.
const FEW: usize = 12;

pub fn narrowing(narrowing: &Narrowing, messages: &Messages) {
    if narrowing.steps.is_empty() {
        println!("No tests yet. Use `cancraft ask --expect`, or `cancraft test` on a marker.");
        return;
    }
    println!("{} ids heard. Left after each step:", narrowing.ids.len());
    for step in &narrowing.steps {
        let expects = expected(step.expects);
        let marker = step
            .marker
            .map_or(String::new(), |marker| format!(" (marker {marker})"));
        let left = match step.when {
            Some(_) => step.left.to_string(),
            None => "not done yet".into(),
        };
        println!(
            "    test {} {expects}, {}{marker}: {left}",
            step.test, step.number
        );
    }
    for test in &narrowing.empty {
        println!(
            "Nothing at all reacted in test {test}, so it proves nothing. Ask what they did, or try \
             something that does send a message."
        );
    }
    // A number that follows a target does so however noisy it is.
    let by_bits = |step: &narrow::Step| step.expects != Expects::Follow;
    if narrowing.steps.iter().any(by_bits) && narrowing.quiet_us < 10_000_000 {
        println!("Too little quiet time to recognise noise. Ask for 15 s with nothing touched.");
    }
    let dials = narrowing.ids.iter();
    let dials = dials.filter_map(|id| Some((id.bus, id.id, id.dial.as_ref()?)));
    let mut dials: Vec<(Bus, CanId, &Dial)> = dials.collect();
    dials.sort_by(|a, b| b.2.like.abs().total_cmp(&a.2.like.abs()));
    for (bus, id, dial) in dials.iter().take(FEW) {
        print_dial(*bus, *id, dial, messages);
    }
    if dials.len() > FEW {
        println!("And {} more.", dials.len() - FEW);
    }
    // Single bits say nothing more about one that is known to be a number.
    let changes = narrowing.ids.iter().filter(|id| id.dial.is_none());
    let mut changes: Vec<&Change> = changes.filter_map(|id| id.change.as_ref()).collect();
    changes.sort_by_key(|change| change.elsewhere);
    for change in changes.iter().take(FEW) {
        print_change(change, messages);
    }
    if changes.len() > FEW {
        println!("And {} more.", changes.len() - FEW);
    }
}

fn print_dial(bus: Bus, id: CanId, dial: &Dial, messages: &Messages) {
    let name = messages
        .get(bus, id)
        .map_or("unknown", |message| &message.name);
    let way = match dial.like < 0. {
        true => ", the other way round",
        false => "",
    };
    println!(
        "{} {name} ({:.0}% alike{way}, {:.1} s behind)",
        IdArg(bus, id),
        (dial.like.abs() * 100.).floor(),
        dial.late_ms as f64 / 1000.
    );
    let signal = &dial.signal;
    let order = match signal.order {
        ByteOrder::Little => "little",
        ByteOrder::Big => "big",
    };
    println!(
        "    signal: start = {}, length = {}, order = \"{order}\", signed = {}",
        signal.start, signal.length, signal.signed
    );
}

fn expected(expects: Expects) -> &'static str {
    match expects {
        Expects::Quiet => "quiet",
        Expects::Change => "change",
        Expects::NoChange => "no change",
        Expects::Follow => "follow",
    }
}

/// Seconds into the investigation, as `cancraft next --since` reads it.
pub fn since(at_us: u64, investigation: &Investigation) -> String {
    let since = at_us.saturating_sub(investigation.info.started_us);
    format!("{:.6}", since as f64 / 1e6)
}

pub fn news(
    investigation: &Investigation,
    since_us: u64,
    closed: bool,
    found: &Narrowing,
    messages: &Messages,
    as_json: bool,
) -> anyhow::Result<()> {
    let news = investigation.news(since_us);
    let latest = news.last().map_or(since_us, |(at_us, _)| *at_us);
    let since = since(latest, investigation);
    if as_json {
        let entries: Vec<&Entry> = news.iter().map(|(_, entry)| *entry).collect();
        return json(&json!({
            "news": entries,
            "narrowing": found,
            "since": since,
            "ended": closed,
        }));
    }
    // A note or an answered question leaves the search where it was.
    let searched = news.iter().any(|(_, entry)| match entry.what {
        What::Marker { .. } | What::Moved { .. } | What::Test { .. } => true,
        _ => investigation.test_of(entry.number).is_some(),
    });
    for (_, entry) in news {
        println!("{}", entry_line(entry, investigation));
    }
    if searched && !found.steps.is_empty() {
        narrowing(found, messages);
    }
    if closed {
        println!("The person ended the investigation.");
        return Ok(());
    }
    for ask in investigation.unanswered() {
        println!("Still waiting: {}", entry_line(ask, investigation));
    }
    println!("For what they do after this: cancraft next --since {since}");
    Ok(())
}

/// `00→01→00` went back, `00→01 stayed` did not.
fn step(step: &Step) -> String {
    let Step {
        before,
        during,
        after,
    } = step;
    match after {
        Some(after) if after == during => format!("{before:02X}→{during:02X} stayed"),
        Some(after) => format!("{before:02X}→{during:02X}→{after:02X}"),
        None => format!("{before:02X}→{during:02X}"),
    }
}

pub fn history(
    frames: impl Iterator<Item = TimedFrame>,
    id: IdArg,
    investigation: &Investigation,
    messages: &Messages,
    as_json: bool,
) -> anyhow::Result<()> {
    let known = messages.get(id.0, id.1);
    let mut latest = None;
    let mut changes = Vec::new();
    let mut count = 0_u64;
    for frame in frames {
        count += 1;
        if latest.replace(frame.frame.data) != Some(frame.frame.data) {
            changes.push((frame.at_us, frame.frame.data));
        }
    }
    if as_json {
        return json(&changes);
    }
    for (at_us, data) in &changes {
        println!(
            "{} {data} {}",
            when(*at_us, investigation),
            meaning(known, data)
        );
    }
    println!(
        "{} changes in {count} frames",
        changes.len().saturating_sub(1)
    );
    Ok(())
}

/// What a wait for changes saw: data before and after.
pub fn changed(
    changes: &BTreeMap<(Bus, CanId), (Option<Payload>, Payload)>,
    messages: &Messages,
    as_json: bool,
) -> anyhow::Result<()> {
    if as_json {
        let changes: Vec<_> = changes
            .iter()
            .map(|((bus, id), (before, now))| json!({"bus": bus, "id": id, "before": before, "now": now}))
            .collect();
        return json(&changes);
    }
    for ((bus, id), (before, now)) in changes {
        let meaning = meaning(messages.get(*bus, *id), now);
        let id = IdArg(*bus, *id);
        match before {
            None => println!("{id} appeared: {now} {meaning}"),
            Some(before) if before == now => {
                println!("{id} changed and went back to {now} {meaning}");
            }
            Some(before) => println!("{id} {before}→{now} {meaning}"),
        }
    }
    Ok(())
}
