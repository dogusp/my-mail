//! Settings → Rules (DESIGN §3.42) against a fake Microsoft that keeps the rules of the Inbox.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::{Mock, Request, Respond, ResponseTemplate, matchers};

use super::desk::{App, Desk, first_sign_in, keysym};
use super::{end, key, open_settings, tab_to};

const RULES: &str = "/mailFolders/inbox/messageRules";

/// The rules at Microsoft, and what was asked of them.
#[derive(Default)]
struct Kept {
    rules: Vec<Value>,
    /// Every change that came: its method, the rule, and what it says.
    changes: Vec<(String, String, Value)>,
    /// Changes are not taken.
    refuses: bool,
}

#[derive(Clone)]
struct Rules(Arc<Mutex<Kept>>);

impl Respond for Rules {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut kept = self.0.lock().unwrap();
        let (_, id) = request.url.path().split_once(RULES).unwrap();
        let id = id.trim_start_matches('/').to_owned();
        let method = request.method.as_str().to_owned();
        let body = if request.body.is_empty() {
            Value::Null
        } else {
            request.body_json().unwrap()
        };
        let there = kept.rules.iter().position(|rule| rule["id"] == *id);
        let refused = |status, code: &str| {
            ResponseTemplate::new(status)
                .set_body_json(json!({ "error": { "code": code, "message": "No." } }))
        };
        if method != "GET" {
            kept.changes
                .push((method.clone(), id.clone(), body.clone()));
            if kept.refuses {
                return refused(400, "ErrorInvalidRequest");
            }
        }
        match (method.as_str(), there) {
            ("GET", _) if id.is_empty() => {
                ResponseTemplate::new(200).set_body_json(json!({ "value": kept.rules }))
            }
            ("POST", _) => {
                let mut rule = body;
                rule["id"] = json!(format!("made-{}", kept.changes.len()));
                rule["hasError"] = json!(false);
                rule["isReadOnly"] = json!(false);
                kept.rules.push(rule.clone());
                ResponseTemplate::new(201).set_body_json(rule)
            }
            (_, None) => refused(404, "ErrorItemNotFound"),
            ("GET", Some(at)) => ResponseTemplate::new(200).set_body_json(&kept.rules[at]),
            ("PATCH", Some(at)) => {
                for (name, value) in body.as_object().unwrap() {
                    kept.rules[at][name] = value.clone();
                }
                ResponseTemplate::new(200).set_body_json(&kept.rules[at])
            }
            ("DELETE", Some(at)) => {
                kept.rules.remove(at);
                ResponseTemplate::new(204)
            }
            _ => refused(405, "ErrorInvalidRequest"),
        }
    }
}

impl Rules {
    /// Those of `desk`'s mailbox: one that can be changed, and one made elsewhere that sends mail on.
    fn at(desk: &Desk) -> Self {
        let rule = |id: &str, name: &str, place: u8, does: Value| {
            json!({
                "id": id, "displayName": name, "sequence": place, "isEnabled": true, "hasError": false,
                "isReadOnly": false, "conditions": { "subjectContains": ["booking"] }, "actions": does,
            })
        };
        let elsewhere = json!([{ "emailAddress": { "name": "", "address": "else@example.org" } }]);
        let rules = Self(Arc::new(Mutex::new(Kept {
            rules: vec![
                rule(
                    "r1",
                    "Travel",
                    1,
                    json!({ "markAsRead": true, "stopProcessingRules": false }),
                ),
                rule("r2", "Boss", 2, json!({ "forwardTo": elsewhere })),
            ],
            ..Kept::default()
        })));
        let mock = Mock::given(matchers::path_regex(format!("{RULES}(/[^/]+)?$")))
            .respond_with(rules.clone())
            // Before the mailbox, which knows no rules.
            .with_priority(1);
        desk.runtime.block_on(mock.mount(desk.graph.server()));
        rules
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap()
    }

    /// Waits for the change after `before` of them, and gives it.
    fn change(&self, desk: &Desk, before: usize) -> (String, String, Value) {
        // A deletion waits until Undo is over.
        desk.wait_up_to(Duration::from_secs(60), "a change at Microsoft", |_| {
            self.kept().changes.len() > before
        });
        let kept = self.kept();
        assert_eq!(kept.changes.len(), before + 1, "{:?}", kept.changes);
        kept.changes[before].clone()
    }
}

/// What the page shows: how many rules, how many of them on, one of them locked, and the bar over them.
fn shown(rules: usize, on: usize, notice: &str) -> String {
    format!("rules shown state=\"rules\" rules={rules} on={on} locked=1 notice=\"{notice}\"")
}

/// From a rule with the keyboard on it: everything one does with rules, and each time what Microsoft was told.
#[test]
fn a_rule_is_made_changed_switched_off_and_deleted() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let rules = Rules::at(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_settings(&mut app, 3, "Rules");
    app.expect(&shown(2, 2, ""));

    // The one made elsewhere is shown, and Enter has only its menu.
    tab_to(&mut app, "ruleList");
    app.press(&[keysym::END]);
    app.press(&[keysym::RETURN]);
    app.expect("kind=MenuItem");
    app.press(&[keysym::ESCAPE]);
    app.focus("ruleList");

    // A new one. The first change is asked about, and Cancel sends nothing.
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("newRule");
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    app.press(&[keysym::ESCAPE]);
    app.focus("newRule");
    write_a_rule(&mut app);
    app.press(&[keysym::CONTROL, key(b's')]);
    app.focus("warningCancel");
    app.press(&[keysym::RETURN]);
    app.focus("lineFolder");
    assert!(
        rules.kept().changes.is_empty(),
        "nothing is sent after Cancel"
    );
    app.press(&[keysym::CONTROL, key(b's')]);
    app.focus("warningCancel");
    app.press(&[keysym::TAB]);
    app.focus("warningChange");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&shown(3, 3, ""), "focus moved item=newRule "]);
    let (method, _, said) = rules.change(&desk, 0);
    assert_eq!(method, "POST");
    assert_eq!(said["displayName"], "rowing");
    assert_eq!(said["isEnabled"], true);
    assert_eq!(
        said["conditions"]["fromAddresses"][0]["emailAddress"]["address"],
        "club@example.org"
    );
    assert_eq!(said["actions"]["moveToFolder"], "f-archive");

    // Its name is another. The question does not come again.
    tab_to(&mut app, "ruleList");
    app.press(&[keysym::END]);
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.type_text("regatta");
    app.press(&[keysym::CONTROL, key(b's')]);
    app.focus("ruleList");
    let (method, made, said) = rules.change(&desk, 1);
    assert_eq!((method.as_str(), made.as_str()), ("PATCH", "made-1"));
    assert_eq!(said["displayName"], "regatta");
    assert_eq!(said["actions"]["moveToFolder"], "f-archive");

    // Off.
    app.press(&[keysym::SPACE]);
    app.expect(&shown(3, 2, ""));
    let (method, id, said) = rules.change(&desk, 2);
    assert_eq!((method, id), ("PATCH".to_owned(), made.clone()));
    assert_eq!(said, json!({ "isEnabled": false }));

    // Microsoft doesn't take it: the page says so, and "Try again" does it once it is better.
    rules.kept().refuses = true;
    app.press(&[keysym::SPACE]);
    app.expect("notice=\"refused\"");
    let (method, id, said) = rules.change(&desk, 3);
    assert_eq!((method, id), ("PATCH".to_owned(), made.clone()));
    assert_eq!(said, json!({ "isEnabled": true }));
    rules.kept().refuses = false;
    go_back_to(&mut app, "noticeAction");
    app.press(&[keysym::RETURN]);
    app.expect(&shown(3, 3, ""));
    rules.change(&desk, 4);
    assert_eq!(rules.kept().rules[2]["isEnabled"], true);

    // Deleted, and back before anything was sent; then for good.
    tab_to(&mut app, "ruleList");
    app.press(&[keysym::END]);
    app.press(&[keysym::DELETE]);
    app.expect_each(&[&shown(2, 2, ""), "toast shown"]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect(&shown(3, 3, ""));
    assert_eq!(rules.kept().changes.len(), 5, "nobody was told");
    app.press(&[keysym::END]);
    app.press(&[keysym::DELETE]);
    app.expect_each(&[&shown(2, 2, ""), "toast shown"]);
    let (method, id, _) = rules.change(&desk, 5);
    assert_eq!((method, id), ("DELETE".to_owned(), made));
    let left: Vec<Value> = rules
        .kept()
        .rules
        .iter()
        .map(|rule| rule["id"].clone())
        .collect();
    assert_eq!(left, ["r1", "r2"]);
    end(app);
}

/// From "New rule…": mail from club@example.org goes to the archive. The keyboard stays on the folder.
fn write_a_rule(app: &mut App) {
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    app.type_text("rowing");
    tab_to(app, "fieldInput");
    app.type_text("club");
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.org");
    tab_to(app, "lineFolder");
    app.press(&[keysym::RETURN]);
    app.focus("folderField");
    app.type_text("archive");
    app.press(&[keysym::RETURN]);
    app.focus("lineFolder");
}

/// Shift+Tab until the keyboard is on `item`.
fn go_back_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::SHIFT, keysym::TAB]);
        if app
            .expect("focus moved item=")
            .contains(&format!("item={item} "))
        {
            return;
        }
    }
    panic!("Shift+Tab never reaches {item}");
}

/// The same places where there is room for one pane only, each with its way back; and on X11 the editor stays open while
/// the window gets wide and narrow.
#[test]
fn the_rules_in_the_smallest_window() {
    let Some(desk) = Desk::with_screen((500, 560)) else {
        return;
    };
    Rules::at(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_settings(&mut app, 3, "Rules");
    // Until they are read no new one can be made, and the way back would get the keyboard.
    app.expect(&shown(2, 2, ""));
    desk.picture("rules-sections");
    app.press(&[keysym::RETURN]);
    app.focus("newRule");
    tab_to(&mut app, "ruleList");
    desk.picture("rules-page");
    app.press(&[keysym::MENU]);
    app.expect("kind=MenuItem");
    desk.picture("rules-menu");
    app.press(&[keysym::ESCAPE]);
    app.focus("ruleList");
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    desk.picture("rules-editor");
    tab_to(&mut app, "lineWhat");
    app.press(&[keysym::ESCAPE]);
    app.focus("ruleList");
    app.press(&[keysym::ESCAPE]);
    app.focus("settingsNavigation");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    end(app);
}

/// What the rules open stays, with the keyboard in it, while the window gets narrow and wide.
#[test]
fn the_rules_stay_open_while_the_window_changes() {
    let Some(desk) = Desk::with_screen((1280, 800)) else {
        return;
    };
    if desk.is_wayland() {
        // Only the user makes a window there wider; `tst_Rules.qml` and `tst_SettingsRules.qml` do it there.
        return;
    }
    Rules::at(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    let width = |app: &App, width| app.keys.as_ref().unwrap().x11().resize(width);
    open_settings(&mut app, 3, "Rules");
    tab_to(&mut app, "ruleList");
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    width(&app, 500);
    app.expect("where a message is read beside=false");
    desk.picture("rules-editor-narrow");
    width(&app, 1000);
    app.expect("where a message is read beside=true");
    width(&app, 500);
    app.expect("where a message is read beside=false");
    app.press(&[keysym::ESCAPE]);
    app.focus("ruleList");
    app.press(&[keysym::ESCAPE]);
    app.focus("settingsNavigation");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    end(app);
}
