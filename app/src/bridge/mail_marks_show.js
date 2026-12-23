// Marks places in the text that mail_marks_read.js read, `[start, length]` each and in order
// (mail_marks.rs). A highlight is no part of the page: its elements stay as they are, and none of its
// rules can tell. The style is for the screen only, so nothing of it is printed.
((places, style) => {
    "use strict"
    const pieces = globalThis.myMailPieces ?? []
    const highlight = new Highlight()
    let at = 0
    for (const [start, length] of places) {
        const end = start + length
        while (at < pieces.length && pieces[at].start + pieces[at].length <= start)
            ++at
        let last = at
        while (last + 1 < pieces.length && pieces[last + 1].start < end)
            ++last
        if (last >= pieces.length)
            break
        const offset = (piece, position) => Math.max(0, Math.min(piece.length, position - piece.start))
        highlight.add(new StaticRange({
            startContainer: pieces[at].node,
            startOffset: offset(pieces[at], start),
            endContainer: pieces[last].node,
            endOffset: offset(pieces[last], end)
        }))
    }
    if (highlight.size === 0) {
        CSS.highlights.delete("my-mail-search")
        return 0
    }
    const sheet = new CSSStyleSheet()
    sheet.replaceSync(style)
    // Not through the document itself: see mail_marks_read.js.
    Object.getOwnPropertyDescriptor(Document.prototype, "adoptedStyleSheets").set.call(document, [sheet])
    CSS.highlights.set("my-mail-search", highlight)
    return highlight.size
})
