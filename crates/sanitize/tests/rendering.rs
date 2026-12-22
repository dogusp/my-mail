//! What a browser makes of the page: which rules win and what lies on top, computed by a real
//! engine. It needs Chrome or Chromium, the engine of Qt `WebEngine`; without one the test says so
//! and checks nothing.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use my_mail_sanitize::{Colour, PageColours, Policy, sanitize};

const BROWSERS: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
];

const COLOURS: PageColours = PageColours {
    background: Colour {
        red: 255,
        green: 255,
        blue: 255,
    },
    text: Colour {
        red: 0,
        green: 0,
        blue: 0,
    },
    link: Colour {
        red: 0,
        green: 0,
        blue: 200,
    },
    dark: false,
};

fn browser() -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .flat_map(|folder| BROWSERS.iter().map(move |name| folder.join(name)))
        .find(|file| file.is_file())
}

/// Text as a JavaScript string that is safe inside a `<script>`.
fn literal(text: &str) -> String {
    let mut out = String::from("\"");
    for unit in text.encode_utf16() {
        write!(out, "\\u{unit:04x}").unwrap();
    }
    out.push('"');
    out
}

/// Loads each message's page in a frame and returns what its expression gives there, `d` being
/// the document and `css(selector, property)` a computed style.
fn evaluate(browser: &PathBuf, cases: &[(&str, &str, &str)]) -> Vec<String> {
    let mut html = String::from("<!DOCTYPE html><meta charset=utf-8><body><script>const all=[];");
    for (message, expression, _) in cases {
        let page = sanitize(message, &Policy::default()).page(&COLOURS);
        write!(
            html,
            "all.push([{},(d,css)=>{expression}]);",
            literal(&page)
        )
        .unwrap();
    }
    html.push_str(
        "for(const c of all){const f=document.createElement('iframe');f.width=600;f.height=400;\
         f.srcdoc=c[0];document.body.append(f);c[2]=f}\
         addEventListener('load',()=>{const out=all.map(([,run,f])=>{\
         const d=f.contentDocument,css=(s,p)=>f.contentWindow.getComputedStyle(d.querySelector(s))[p];\
         f.scrollIntoView();try{return String(run(d,css))}catch(e){return 'error '+e}});\
         document.body.textContent='';const pre=document.createElement('pre');\
         pre.textContent='RESULT'+out.join('\\u2028')+'END';document.body.append(pre)})</script>",
    );
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sanitize-rendering-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("page.html");
    let output = folder.join("dom.html");
    fs::write(&file, html).unwrap();
    let mut child = Command::new(browser)
        .args([
            "--headless=new",
            "--no-first-run",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--disable-extensions",
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--window-size=800,600",
            "--dump-dom",
        ])
        // In a container the browser's own sandbox has no user namespaces, and the page is ours.
        .args(env::var_os("CI").map(|_| "--no-sandbox"))
        .arg(format!(
            "--user-data-dir={}",
            folder.join("profile").display()
        ))
        .arg(format!("file://{}", file.display()))
        .stdout(fs::File::create(&output).unwrap())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(120) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the browser did not finish");
        }
        thread::sleep(Duration::from_millis(50));
    }
    let dom = fs::read_to_string(&output).unwrap();
    // The browser may still be writing to its profile.
    let _ = fs::remove_dir_all(&folder);
    let result = dom
        .rsplit_once("<pre>RESULT")
        .and_then(|(_, rest)| rest.split_once("END</pre>"))
        .unwrap_or_else(|| panic!("no result from the browser: {dom:.500}"))
        .0;
    result.split('\u{2028}').map(str::to_owned).collect()
}

#[test]
fn the_page_looks_as_the_message_says() {
    let Some(browser) = browser() else {
        // Written directly, so it is seen even though the test passes.
        writeln!(
            io::stderr(),
            "\nSKIPPED: the rendering is not checked, there is no Chrome or Chromium in PATH"
        )
        .unwrap();
        return;
    };
    let cases: &[(&str, &str, &str)] = &[
        // The message's body, by every name it has.
        (
            "<style>body{background:#0a0a0a;font-size:20px}</style>x",
            "css('my-mail-body','backgroundColor')+css('my-mail-body','fontSize')",
            "rgb(10, 10, 10)20px",
        ),
        (
            "<style>html{color:#0a0a0a}body p{color:#010203}body.k>p.k{color:#040506}</style>\
             <body class=k><b>x</b><p>x</p><p class=k>x",
            "[css('b','color'),css('p','color'),css('p.k','color')].join()",
            "rgb(10, 10, 10),rgb(1, 2, 3),rgb(4, 5, 6)",
        ),
        // Links look as the message says, and as links when it says nothing.
        (
            "<style>a{color:#010203;text-decoration:none}</style><a href=https://example.com/>x</a>",
            "css('a','color')+css('a','textDecorationLine')",
            "rgb(1, 2, 3)none",
        ),
        (
            "<a href=https://example.com/>x</a>",
            "css('a','color')+css('a','textDecorationLine')",
            "rgb(0, 0, 200)underline",
        ),
        // The rules weigh among each other as they were written.
        (
            "<style>p.k{color:#010203}p{color:#040506}*{color:#070809}</style><p class=k>x</p><i>x</i>",
            "css('p','color')+css('i','color')",
            "rgb(1, 2, 3)rgb(7, 8, 9)",
        ),
        (
            "<style>@media screen and (min-width:100px){p{color:#010203}}</style><p>x",
            "css('p','color')",
            "rgb(1, 2, 3)",
        ),
        // Nothing around the message is reached.
        (
            "<style>*,:first-child,:last-child,:not(p){display:block;letter-spacing:3px;margin:9px}</style>x",
            "[css('body','letterSpacing'),css('body','marginTop'),css('html','letterSpacing'),\
             css('head','display'),css('style','display'),css('my-mail-body','letterSpacing')].join()",
            "normal,0px,normal,none,none,3px",
        ),
        // What cannot be seen does not lie over what follows it.
        (
            "<div style='height:0;overflow:visible;opacity:0'><a id=e href=https://example.net/>\
             x<br>x<br>x<br>x</a></div><a id=b href=https://example.com/>x</a>",
            "(r=>d.elementFromPoint(r.x+2,r.y+r.height/2).id)(d.querySelector('#b').getBoundingClientRect())",
            "b",
        ),
        (
            "<style>.e{opacity:0;height:0}.e.e{overflow:visible!important}</style>\
             <div class=e><a id=e href=https://example.net/>&nbsp;<br>&nbsp;<br>&nbsp;</a></div>\
             <a id=b href=https://example.com/>x</a>",
            "(r=>d.elementFromPoint(r.x+2,r.y+r.height/2).id)(d.querySelector('#b').getBoundingClientRect())",
            "b",
        ),
    ];
    let results = evaluate(&browser, cases);
    assert_eq!(results.len(), cases.len());
    for ((message, _, expected), result) in cases.iter().zip(results) {
        assert_eq!(result, *expected, "{message}");
    }
}
