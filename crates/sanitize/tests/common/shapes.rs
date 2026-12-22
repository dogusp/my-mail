//! Messages that cost the most for their size, for the tests and the benchmark.

/// `before`, a number and `after`, for each number below `count`.
fn numbered(count: usize, before: &str, after: &str) -> String {
    let mut out = String::new();
    for n in 0..count {
        out.push_str(before);
        out.push_str(&n.to_string());
        out.push_str(after);
    }
    out
}

/// One message of about `size` bytes for each shape.
pub(crate) fn expensive(size: usize) -> Vec<(&'static str, String)> {
    let many = |piece: &str| piece.repeat(size / piece.len());
    let attributes = format!("<p{}", numbered(size / 12, " a", "=1"));
    let formatting = numbered(size / 12, "<b class=a", ">");
    let long = "x".repeat(size / 2);
    vec![
        ("attributes", format!("{attributes}>text")),
        ("attributes that never end", attributes),
        ("body tags", numbered(size / 13, "<body a", ">")),
        ("formatting", format!("{formatting}{}", many("<p>x"))),
        (
            "formatting closed by blocks",
            numbered(size / 25, "<p><i class=a", ">x</p>"),
        ),
        (
            "a long class opened again",
            format!("<p><b class={long}>{}", "</p><p>x".repeat(size / 16)),
        ),
        (
            "junk style opened again",
            format!("<p><b style=x:{long}>{}", "</p><p>x".repeat(size / 16)),
        ),
        ("foster parents", format!("<table>{}", many("x<b>"))),
        ("foster text", format!("<table>{}", many("x<tr>"))),
        ("adoption", many("<a><div>")),
        ("adoption with children", many("<a><p>x</a>")),
        (
            "unmatched end tags",
            format!("{}{}", "<div>".repeat(250), many("</x>")),
        ),
        (
            "unmatched end tags in spans",
            format!("{}{}", "<span>".repeat(520), many("</x>")),
        ),
        (
            "unmatched </b>",
            format!("{}{}", "<span>".repeat(520), many("</b>")),
        ),
        (
            "unmatched </li>",
            format!("{}{}", "<span>".repeat(520), many("</li>")),
        ),
        (
            "unmatched </h1>",
            format!("{}{}", "<span>".repeat(520), many("</h1>")),
        ),
        (
            "unmatched </a> in formatting",
            format!("{}{}", numbered(260, "<b class=", ">"), many("</a>")),
        ),
        // The parser does not say that the first one closed.
        (
            "end tags after their element",
            format!("{}<x></x>{}", "<span>".repeat(520), many("</x>")),
        ),
        (
            "pairs in spans",
            format!("{}{}", "<span>".repeat(520), many("<p></p>")),
        ),
        (
            "end tags that make elements",
            format!("{}{}", "<span>".repeat(520), many("</p>")),
        ),
        (
            "formatting in paragraphs",
            format!("{}{}", numbered(250, "<b class=a", ">"), many("<p>x")),
        ),
        ("markers", many("<a><p><marquee>")),
        ("empty comments", many("x<!>")),
        ("comments", many("<!--")),
        ("less than", many("<")),
        ("character references", many("&#x")),
        ("lines", format!("<pre>{}", many("x\n"))),
        ("select", format!("<select>{}", many("<option>"))),
        ("cdata", format!("<svg>{}", many("<![CDATA["))),
        ("blocks of css", format!("<style>{}", many("{"))),
        (
            "functions of css",
            format!("<p style='width:{}'>", many("calc(")),
        ),
        ("selectors", format!("<style>{}{{color:red}}", many("a>b,"))),
        (
            "one selector",
            format!("<style>{}{{color:red}}", many("a ")),
        ),
        (
            "nested not",
            format!("<style>{}{{color:red}}", many(":not(")),
        ),
        ("media", format!("<style>{}", many("@media all{"))),
        ("strings", format!("<style>{}", many("'\n\""))),
        ("css comments", format!("<style>{}", many("/*"))),
        (
            "declarations",
            format!("<p style='{}'>", many("color:red;")),
        ),
        (
            "urls",
            format!("<p style='background:{}'>", many("url(cid:a),")),
        ),
        (
            "a mail link's words",
            format!(
                "<a href='mailto:{}'>{}",
                "a@b.example,".repeat(1200),
                many("x@y.example ")
            ),
        ),
        (
            "addresses in a word",
            format!("<a href=https://example.com>{}", many("https://")),
        ),
        ("links", many("<a href=mailto:a@b.example>c</a>")),
        (
            "values that never settle",
            format!(
                "<style>{}</style><a href=mailto:////////////x>k</a>{}",
                "p a.b:not(.c){color:rgba(1,2,3,.5)}".repeat((size / 2).min(500_000) / 35),
                many("<p style='color:red;margin:0 0 0 0'>&lt;x</p>")
            ),
        ),
        (
            "a link's words",
            format!("<a href=https://example.com>{}", many("a@b.example ")),
        ),
    ]
}
