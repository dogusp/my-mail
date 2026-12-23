//! A mail written with the pointer: every control is found by the name it has for a screen reader.

use super::desk::App;
use super::{end, go_back, go_to_new_window, sends, server, start_aloud};

#[test]
fn a_mail_is_written_with_the_pointer() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    let click = |app: &App, name: &str| {
        let place = eyes.place(&desk, name);
        app.keys.as_ref().unwrap().x11().click(place, 1);
    };
    click(&app, "New mail");
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    app.focus("toInput");
    app.type_text("sam");
    app.press(&[super::keysym::SHIFT, super::key(b'2')]);
    app.type_text("example.com");
    click(&app, "Subject");
    app.focus("subjectInput");
    app.type_text("plan");
    click(&app, "Message");
    app.focus("bodyArea");
    app.type_text("hello");
    let file = desk.folder.join("home").join("plan.txt");
    std::fs::write(&file, b"a plan").unwrap();
    desk.choices.lock().unwrap().push(file);
    click(&app, "Attach");
    app.expect("draft files shown states=[\"ready\"]");
    click(&app, "Remove plan.txt");
    app.expect("draft files shown states=[]");
    click(&app, "Send");
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    click(&app, "Undo");
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    assert_eq!(sends(&desk), 0);
    click(&app, "Send");
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    assert_eq!(server(&desk, "f-sent")[0].0, "plan");
    assert_eq!(sends(&desk), 1);
    end(app);
}
