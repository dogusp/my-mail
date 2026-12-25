//! What a browser makes of the page: which rules win and what lies on top, computed by a real
//! engine. It needs Chrome or Chromium, the engine of Qt `WebEngine`; without one the test says so
//! and checks nothing.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use my_mail_sanitize::{Colour, PageColours, Policy, sanitize};
use proptest::prelude::*;
use proptest::strategy::ValueTree as _;
use proptest::test_runner::TestRunner;

/// How often the browser was asked: the tests run beside each other, and each has a folder of its own.
static ASKED: AtomicUsize = AtomicUsize::new(0);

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
    quote: Colour {
        red: 90,
        green: 90,
        blue: 90,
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
         addEventListener('load',async()=>{const out=await Promise.all(all.map(async([,run,f])=>{\
         const d=f.contentDocument,css=(s,p)=>f.contentWindow.getComputedStyle(d.querySelector(s))[p];\
         f.scrollIntoView();try{return String(await run(d,css))}catch(e){return 'error '+e}}));\
         document.body.textContent='';const pre=document.createElement('pre');\
         pre.textContent='RESULT'+out.join('\\u2028')+'END';document.body.append(pre)})</script>",
    );
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "sanitize-rendering-{}-{}",
        std::process::id(),
        ASKED.fetch_add(1, Ordering::Relaxed)
    ));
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
            // Until the answers that take a while are there.
            "--virtual-time-budget=100000",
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

/// The browser, or `None` after saying that nothing is checked.
#[allow(clippy::explicit_write)] // `eprintln!` is kept from sight when a test passes.
fn browser_or_say_so() -> Option<PathBuf> {
    let browser = browser();
    if browser.is_none() {
        // Written directly, so it is seen even though the test passes.
        writeln!(
            io::stderr(),
            "\nSKIPPED: the rendering is not checked, there is no Chrome or Chromium in PATH"
        )
        .unwrap();
    }
    browser
}

#[test]
fn the_page_looks_as_the_message_says() {
    let Some(browser) = browser_or_say_so() else {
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
            "<style>html{color:#aa0a0a}body p{color:#910203}body.k>p.k{color:#040506}</style>\
             <body class=k><b>x</b><p>x</p><p class=k>x",
            "[css('b','color'),css('p','color'),css('p.k','color')].join()",
            "rgb(170, 10, 10),rgb(145, 2, 3),rgb(4, 5, 6)",
        ),
        // Links look as the message says, and as links when it says nothing.
        (
            "<style>a{color:#910203;text-decoration:none}</style><a href=https://example.com/>x</a>",
            "css('a','color')+css('a','textDecorationLine')",
            "rgb(145, 2, 3)none",
        ),
        (
            "<a href=https://example.com/>x</a>",
            "css('a','color')+css('a','textDecorationLine')",
            "rgb(0, 0, 200)underline",
        ),
        // The rules weigh among each other as they were written.
        (
            "<style>p.k{color:#910203}p{color:#040506}*{color:#070809}</style><p class=k>x</p><i>x</i>",
            "css('p','color')+css('i','color')",
            "rgb(145, 2, 3)rgb(7, 8, 9)",
        ),
        (
            "<style>@media screen and (min-width:100px){p{color:#910203}}</style><p>x",
            "css('p','color')",
            "rgb(145, 2, 3)",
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

/// Draws the page and says what is in it that could be a bar of ours: an `area` of 60 by 8 pixels without
/// any of the ground in it, or a `frame`, a part of the ground at least 100 by 12 pixels large that
/// nothing connects with the rest.
const WHAT_IS_DRAWN: &str = "new Promise((done,fail)=>{const W=600,H=400;\
    const xml=new XMLSerializer().serializeToString(d.documentElement);\
    const svg='<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"'+W+'\" height=\"'+H+'\">\
        <foreignObject width=\"'+W+'\" height=\"'+H+'\">'+xml+'</foreignObject></svg>';\
    const image=new Image();image.onerror=()=>fail('no picture');image.onload=()=>{\
        const canvas=document.createElement('canvas');canvas.width=W;canvas.height=H;\
        const g=canvas.getContext('2d');g.fillStyle='#fff';g.fillRect(0,0,W,H);g.drawImage(image,0,0);\
        const p=g.getImageData(0,0,W,H).data,ink=new Uint8Array(W*H);let any=0;\
        for(let i=0;i<W*H;i++)any+=ink[i]=Math.min(p[4*i],p[4*i+1],p[4*i+2])<232?1:0;\
        const sum=new Uint32Array((W+1)*(H+1)),S=W+1;let area=false;\
        for(let y=1;y<=H;y++)for(let x=1;x<=W;x++){\
            sum[y*S+x]=ink[(y-1)*W+x-1]+sum[(y-1)*S+x]+sum[y*S+x-1]-sum[(y-1)*S+x-1];\
            if(x>=60&&y>=8&&sum[y*S+x]-sum[(y-8)*S+x]-sum[y*S+x-60]+sum[(y-8)*S+x-60]===480)area=true}\
        const flood=start=>{const todo=[start];ink[start]=2;let l=W,r=0,t=H,b=0;while(todo.length){\
            const i=todo.pop(),x=i%W,y=(i-x)/W;l=Math.min(l,x);r=Math.max(r,x);t=Math.min(t,y);b=Math.max(b,y);\
            for(const [j,ok] of [[i-1,x>0],[i+1,x<W-1],[i-W,y>0],[i+W,y<H-1]])\
                if(ok&&!ink[j]){ink[j]=2;todo.push(j)}}return r-l>=100&&b-t>=12};\
        for(let x=0;x<W;x++)for(const i of [x,(H-1)*W+x])if(!ink[i])flood(i);\
        for(let y=0;y<H;y++)for(const i of [y*W,y*W+W-1])if(!ink[i])flood(i);\
        let frame=false;for(let i=0;i<W*H;i++)if(!ink[i]&&flood(i))frame=true;\
        done((any?'':'empty ')+(area?'area ':'')+(frame?'frame ':''))};\
    image.src='data:image/svg+xml;charset=utf-8,'+encodeURIComponent(svg)})";

/// Markup out of what a plain message may have, with values at the ends of what is allowed.
fn plain_markup() -> impl Strategy<Value = String> {
    let words = prop::sample::select(vec![
        // Letters without closed shapes, and room that a line can be under.
        "lit xi vik",
        "Hill <a href=https://example.net/>Kill it</a>",
        "x",
        "|<br>|<br>|<br>|",
        "|____________________|",
        "\u{25aa} lit",
        "<u>&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</u>",
        "<s><u>&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</u></s>",
        "<br>",
        "&nbsp;",
        "",
    ]);
    let open = prop::sample::select(vec![
        "p",
        "div",
        "blockquote",
        "ul",
        "ol",
        "li",
        "h1",
        "h6",
        "span",
        "small",
        "sub",
        "sup",
        "pre",
        "u",
        "s",
        "b",
        "center",
        "table cellspacing=0",
        "table cellpadding=40 width='100%'",
        "tr",
        "td",
        "td rowspan=9",
        "div dir=rtl",
        "font size=1",
        "font size=7",
        "dd",
    ]);
    let style = prop::sample::select(vec![
        "",
        "border-left:4px solid #3a4452",
        "border-right:4px solid #3a4452",
        "border:none;border-left:1px solid",
        "border:none",
        "margin:0",
        "margin-left:200px",
        "margin:200px 0 0 200px;text-indent:-48px",
        "padding:0",
        "padding:0 200px",
        "font-size:9px;line-height:1",
        "font-size:48px;line-height:100%",
        "font-size:.6em",
        "text-decoration:underline line-through",
        "text-align:right",
        "white-space:pre-wrap",
        "direction:rtl",
        "color:#000;width:100%",
        "list-style:square inside",
        "vertical-align:bottom",
    ]);
    let leaf = words.prop_map(str::to_owned);
    leaf.prop_recursive(6, 60, 5, move |inner| {
        (
            open.clone(),
            style.clone(),
            prop::collection::vec(inner, 1..5),
        )
            .prop_map(|(open, style, inside)| {
                let name = open.split(' ').next().unwrap_or(open);
                format!("<{open} style='{style}'>{}</{name}>", inside.concat())
            })
    })
}

/// What stays on the theme's ground can be no bar of ours, whatever it is put together from.
#[test]
fn a_plain_message_draws_neither_an_area_nor_a_frame() {
    let Some(browser) = browser_or_say_so() else {
        return;
    };
    // The measure finds both where they are. The last is the third security review's.
    let mut fill =
        String::from("<table cellspacing=0 cellpadding=0 style='table-layout:fixed;width:600px'>");
    for _ in 0..10 {
        fill.push_str("<tr><td><div style='border-top:4px solid #3a4452'></div>");
    }
    let drawn = [
        ("<p style='background:#3a4452'>lit</p>", "area "),
        ("<p style='border:1px solid #3a4452'>lit</p>", "frame "),
        (&*fill, "area "),
    ];
    let mut runner = TestRunner::deterministic();
    let strategy = prop::collection::vec(plain_markup(), 1..5);
    let mut plain = Vec::new();
    while plain.len() < 300 {
        let html = strategy.new_tree(&mut runner).unwrap().current().concat();
        let message = sanitize(&html, &Policy::default());
        if message.report().plain {
            plain.push(html);
        }
    }
    let cases: Vec<_> = drawn
        .iter()
        .map(|(html, expected)| (*html, WHAT_IS_DRAWN, *expected))
        .chain(plain.iter().map(|html| (&**html, WHAT_IS_DRAWN, "")))
        .collect();
    let bars = "|&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;\
                &nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;|<br>";
    let of_letters = format!(
        "<pre style='line-height:1;font-size:16px'>&nbsp;{0}<br>{bars}{bars}|{0}|</pre>",
        "_".repeat(39)
    );
    let mut cases = cases;
    cases.push((&of_letters, WHAT_IS_DRAWN, ""));
    let results = evaluate(&browser, &cases);
    assert_eq!(results.len(), cases.len());
    let mut empty = 0;
    for ((html, _, expected), result) in cases.iter().zip(&results) {
        empty += usize::from(result == "empty ");
        assert_eq!(result.trim_start_matches("empty "), *expected, "{html}");
    }
    assert!(empty < cases.len() / 4, "{empty} of the pages show nothing");
}
