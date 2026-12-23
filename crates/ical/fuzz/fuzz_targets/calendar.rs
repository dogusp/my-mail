#![no_main]
//! A calendar somebody sent: read, counted out, changed, cut and written, and what is written is read as the same.

use jiff::tz::TimeZone;
use libfuzzer_sys::fuzz_target;
use my_mail_ical::{Calendar, Series, Window, free_busy, zone_named};

fn window(zone: &TimeZone) -> Window {
    Window {
        from: "2026-12-01T00:00:00Z".parse().unwrap(),
        until: "2027-12-01T00:00:00Z".parse().unwrap(),
        zone: zone.clone(),
        most: 50,
    }
}

fn again(series: &Series) -> Series {
    let text = series.to_calendar().to_text();
    let mut calendar = Calendar::read(text.as_bytes()).expect("what we write is readable");
    assert_eq!(calendar.series.len(), 1);
    calendar.series.remove(0)
}

fuzz_target!(|bytes: &[u8]| {
    let Ok(calendar) = Calendar::read(bytes) else {
        return;
    };
    let zone = zone_named("Europe/Berlin").unwrap();
    let text = calendar.to_text();
    assert!(text.split("\r\n").all(|line| line.len() <= 75 && !line.contains('\n')));
    let read = Calendar::read(text.as_bytes()).expect("what we write is readable");
    assert_eq!(read.to_text(), text);
    let _ = (calendar.name(), calendar.colour(), free_busy(&calendar), format!("{calendar:?}"));

    for mut series in calendar.series.into_iter().take(4) {
        for event in series.events().take(4) {
            let _ = (event.meeting_links(), event.alarms(), event.attendees(), event.categories(), event.html());
            let _ = (event.end(), event.show_as(), event.class(), event.organizer(), event.modified());
            for file in event.attachments() {
                let _ = (file.name(), file.bytes(), file.link());
            }
        }
        let expansion = series.expand(&window(&zone));
        assert!(expansion.instances.len() <= 50);
        assert_eq!(again(&series).expand(&window(&zone)), expansion);
        let _ = series.bounds(&zone);
        let Some(one) = expansion.instances.get(expansion.instances.len() / 2) else {
            continue;
        };
        assert!(series.instance(one.id, &zone).is_some());
        let now = jiff::Timestamp::UNIX_EPOCH;
        if let Some((before, after)) = series.split_at(one.id, "two", now, &zone) {
            let _ = (again(&before), again(&after));
        }
        let start = one.start.clone();
        series.change(one.id, &zone).expect("it is there").set_summary("a\r\nb");
        assert_eq!(again(&series).expand(&window(&zone)).instances.len(), expansion.instances.len());
        assert!(series.leave_out(one.id, &zone));
        assert!(series.instance(one.id, &zone).is_none());
        // A single one of a series nobody has was all there was.
        if series.any().is_none() {
            continue;
        }
        series.move_to(&start, &start, &zone);
        let _ = again(&series);
    }
});
