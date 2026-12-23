// Reads the text of a message for the search (mail_marks.rs). It runs in a world of its own, which
// the page cannot see into, and it only reads. An element of the message can take the place of a
// member of the document or of a form by its name, so members are taken from where they are defined.
// The answer is the text; where its pieces are is kept in that world, for the marks.
((lines, limit) => {
    "use strict"
    const getter = (type, member) => Object.getOwnPropertyDescriptor(type.prototype, member).get
    const firstChild = getter(Node, "firstChild")
    const nextSibling = getter(Node, "nextSibling")
    const parentNode = getter(Node, "parentNode")
    const localName = getter(Element, "localName")
    const written = getter(CharacterData, "data")
    const root = Document.prototype.querySelector.call(document, "body")
    const pieces = []
    let text = ""
    // What stands between two pieces, so that words of two lines or cells are not one.
    let gap = ""

    const enter = (node) => {
        if (node instanceof Text) {
            const data = written.call(node)
            if (data.length === 0)
                return
            if (text.length > 0)
                text += gap
            gap = ""
            pieces.push({ node: node, start: text.length, length: data.length })
            text += data
        } else if (node instanceof Element) {
            const name = localName.call(node)
            if (name === "br" || lines.has(name))
                gap = "\n"
            else if ((name === "td" || name === "th") && gap === "")
                gap = " "
        }
    }
    const leave = (node) => {
        if (node instanceof Element && lines.has(localName.call(node)))
            gap = "\n"
    }

    for (let node = root; node && text.length < limit;) {
        enter(node)
        let next = firstChild.call(node)
        while (!next && node !== root) {
            leave(node)
            next = nextSibling.call(node)
            if (!next)
                node = parentNode.call(node)
        }
        node = next
    }
    globalThis.myMailPieces = pieces
    return text
})
