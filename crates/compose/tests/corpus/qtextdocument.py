#!/usr/bin/env python3
"""Makes the fixtures that come from Qt: what QTextDocument, the document behind the editor, writes.

    python3 qtextdocument.py            writes editor/*.html, from the documents below
    python3 qtextdocument.py --again    writes again/*.html: loaded/*.html put into the editor and
                                        taken out of it again

It needs PySide6 (Fedora: python3-pyside6) and no display. The tests do not run it; run it when the
Qt version of the application changes, then `UPDATE_EXPECTED=1 cargo test -p my-mail-compose --test
editor` between the two and read the differences. The files are from Qt 6.12.1.
"""

import os
import sys
from pathlib import Path

os.environ["QT_QPA_PLATFORM"] = "offscreen"

from PySide6.QtGui import (  # noqa: E402
    QColor,
    QFont,
    QGuiApplication,
    QTextBlockFormat,
    QTextCharFormat,
    QTextCursor,
    QTextDocument,
    QTextListFormat,
)

HERE = Path(__file__).parent


def new():
    document = QTextDocument()
    document.setDefaultFont(QFont("Ubuntu Sans", 11))
    return document


def from_html(html):
    document = new()
    document.setHtml(html)
    return document


def typed():
    document = new()
    document.setPlainText(
        "Hello Mara,\n\nthe  figures\tare <attached> & final.\n  Indented\n\nJonas"
    )
    return document


def breaks():
    """Shift+Enter, a leading space, an empty line, two steps of indentation."""
    document = new()
    cursor = QTextCursor(document)
    cursor.insertText("first\u2028second\u2028")
    cursor.insertBlock()
    cursor.insertText(" lead")
    cursor.insertBlock()
    cursor.insertBlock()
    block = QTextBlockFormat()
    block.setIndent(2)
    cursor.setBlockFormat(block)
    cursor.insertText("two steps")
    return document


def formatted_list():
    """Formatted bullets: QTextDocument writes two style attributes for them."""
    document = new()
    cursor = QTextCursor(document)
    style = QTextCharFormat()
    style.setFontWeight(500)
    style.setBackground(QColor("yellow"))
    style.setForeground(QColor(1, 2, 3, 128))
    style.setFontPointSize(20)
    style.setFontFamilies(["Comic Neue"])
    cursor.insertText("styled", style)
    bullets = QTextListFormat()
    bullets.setStyle(QTextListFormat.ListSquare)
    cursor.insertList(bullets)
    cursor.insertText("item one")
    cursor.insertBlock()
    cursor.insertText("item two")
    return document


def quoted_list():
    document = new()
    cursor = QTextCursor(document)
    block = QTextBlockFormat()
    block.setLeftMargin(40)
    block.setRightMargin(40)
    cursor.setBlockFormat(block)
    bold = QTextCharFormat()
    bold.setFontWeight(700)
    cursor.insertText("bold and quoted", bold)
    cursor.createList(QTextListFormat.ListDecimal)
    cursor.insertBlock()
    cursor.insertText("plain", QTextCharFormat())
    return document


def markdown():
    document = new()
    document.setMarkdown(
        "- [ ] open\n- [x] done\n\n> quote\n> more\n\n```\ncode  x\n```\n\nand `inline`\n"
    )
    return document


DOCUMENTS = {
    "empty": new,
    "typed": typed,
    "breaks": breaks,
    "formatted_list": formatted_list,
    "quoted_list": quoted_list,
    "markdown": markdown,
    "inline": lambda: from_html(
        "<p>a <b>bold</b> <i>italic</i> <u>under</u> <s>gone</s> "
        "<span style='color:#c01c28'>red</span> <a href='https://example.com/?a=1&b=2'>a "
        "<b>link</b></a> H<sub>2</sub>O x<sup>2</sup> <code>let  x;</code> "
        "<b><i>both</i></b></p>"
    ),
    "lists": lambda: from_html(
        "<div>Before</div><ul style='margin:0'><li style='margin:0'>one<ul>"
        "<li style='margin:0'>deep<ol type=a start=3><li>deeper</li></ol></li></ul></li>"
        "<li style='margin:0'><b>two</b></li></ul><ol start=3><li>x</li><li>y<br>z</li></ol>"
        "<div>after</div>"
    ),
    "quotes": lambda: from_html(
        "<div>x</div><blockquote style='margin:0 40px'><div>q1</div><ul>"
        "<li style='margin:0'>in a quote</li></ul><blockquote style='margin:0 40px'>"
        "<div>q2</div></blockquote><div><br></div></blockquote><div>y</div>"
        "<div style='margin-left:40px'>indented</div>"
    ),
    "blocks": lambda: from_html(
        "<h1>Title</h1><h3>Smaller <i>one</i></h3><pre>fn a() {\n\n    b\t&lt;c&gt;\n}</pre>"
        "<hr><p align=right>right</p><p align=center>centre</p><p align=justify>all</p>"
        "<p dir=rtl>\u05e9\u05dc\u05d5\u05dd</p>"
    ),
    "code": lambda: from_html("<div>x</div><pre><br>  one\n\ntwo  </pre><div>y</div>"),
    "table": lambda: from_html(
        "<table border=1 cellspacing=0 cellpadding=4><tr><th>h</th>"
        "<td colspan=2 bgcolor='#eeeeee'>wide</td></tr><tr><td>1</td><td><b>2</b></td>"
        "<td>3<br>4</td></tr></table><div>after</div><table><tr><td>a<table><tr><td>b</td>"
        "<td>c</td></tr></table></td></tr></table>"
    ),
    "pictures": lambda: from_html(
        "<div>x<img src='image://compose/one@my-mail' width=20 height=10 alt='A chart'>y "
        "<a href='https://example.com'><img src='image://compose/two@my-mail'></a></div>"
        "<div><img src='file:///home/someone/private.png'></div>"
    ),
    "unicode": lambda: from_html(
        "<div>\U0001f600 na\u00efve \u4f60\u597d \u202babc\u202c</div>"
        "<div>\u00a0x\u00a0\u00a0y </div>"
    ),
    "word": lambda: from_html(
        "<html><head><style>p.MsoNormal{margin:0cm;font-size:11.0pt;font-family:Calibri}"
        "</style></head><body lang=EN-GB><p class=MsoNormal>From "
        "<span style='color:#1F497D'>Word</span><o:p></o:p></p><p class=MsoNormal "
        "style='margin-left:36.0pt;text-indent:-18.0pt'>\u00b7"
        "<span style='font:7.0pt \"Times New Roman\"'>&nbsp;&nbsp;&nbsp; </span>point</p>"
        "</body></html>"
    ),
}


def main():
    _application = QGuiApplication([])
    if "--again" in sys.argv:
        target = HERE / "again"
        documents = {
            path.stem: from_html(path.read_text(encoding="utf-8"))
            for path in sorted((HERE / "loaded").glob("*.html"))
        }
    else:
        target = HERE / "editor"
        documents = {name: make() for name, make in DOCUMENTS.items()}
    target.mkdir(exist_ok=True)
    for name, document in documents.items():
        (target / f"{name}.html").write_text(document.toHtml(), encoding="utf-8")


main()
