//! The user guide's list of shortcuts is the one of the code.

use my_mail_core::commands::{COMMANDS, Group, KeyPlace, PLACE_KEYS, place_keys};
use my_mail_search::{Query, Term};

const START: &str = "<!-- shortcuts: start -->\n";
const END: &str = "<!-- shortcuts: end -->";

/// The list as `docs/GUIDE.md` has it: a table for each group that has keys.
fn list() -> String {
    let mut text = String::new();
    for group in [
        Group::Messages,
        Group::Writing,
        Group::GoTo,
        Group::Folders,
        Group::Selecting,
        Group::Window,
    ] {
        let rows: Vec<String> = COMMANDS
            .iter()
            .filter(|command| command.group == group && !command.keys.is_empty())
            .map(|command| format!("| {} | `{}` |\n", command.name, command.keys.join("`, `")))
            .collect();
        if !rows.is_empty() {
            let title = group.title();
            text.extend(["\n**", title, "**\n\n| Action | Keys |\n| --- | --- |\n"]);
            text.extend(rows);
        }
    }
    for place in KeyPlace::ALL {
        let title = place.group().title();
        text.extend(["\n**", title, "**\n\n| Action | Keys |\n| --- | --- |\n"]);
        text.extend(place_keys(place).map(|one| {
            // The rest is the same key on other keyboards.
            format!("| {} | `{}` |\n", one.name, one.keys[0])
        }));
    }
    text.push('\n');
    text
}

#[test]
fn the_guide_lists_every_shortcut() {
    let guide = include_str!("../../../docs/GUIDE.md");
    let (_, rest) = guide.split_once(START).expect("where the list starts");
    let (written, _) = rest.split_once(END).expect("where the list ends");
    let wanted = list();
    let with_keys = COMMANDS.iter().filter(|command| !command.keys.is_empty());
    assert_eq!(
        wanted.matches("| `").count(),
        with_keys.count() + PLACE_KEYS.len()
    );
    assert!(
        written == wanted,
        "docs/GUIDE.md, between the two marks, has to be:\n{wanted}"
    );
}

/// What stands in backticks in `text`.
fn quoted(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

#[test]
fn the_guide_s_searches_are_understood() {
    let guide = include_str!("../../../docs/GUIDE.md");
    let (_, rest) = guide
        .split_once("| Type | To find |\n| --- | --- |\n")
        .expect("the table of filters");
    let (table, rest) = rest.split_once("\n\n").expect("its end");
    let (_, dates) = rest
        .split_once("Dates can be words too:")
        .expect("the dates");
    let dates = dates.lines().next().unwrap_or_default();
    let examples: Vec<&str> = table
        .lines()
        .filter_map(|row| row.split('|').nth(1))
        .chain([dates])
        .flat_map(quoted)
        .collect();
    assert!(examples.len() > 20, "{examples:?}");
    for example in examples {
        let query = Query::parse(example);
        let filters = example.contains(':');
        assert!(
            matches!(query.items(), [item] if matches!(item.term(), Term::Filter(_)) == filters
                && !matches!(item.term(), Term::Unfinished(_))),
            "{example}: {:?}",
            query.items()
        );
    }
}
