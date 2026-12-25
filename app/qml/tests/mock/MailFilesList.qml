import QtQml
import QtQml.Models
import MyMail

// A stand-in for the core's `MailFilesList` (ARCHITECTURE §9.16) in the QML tests: one of the lists of the stand-in `MailFiles`.
ListModel {
    id: model

    property string show
    readonly property var source: MailFiles.lists[show] ?? []

    // A list as a role becomes a model of its own; this is read like one.
    function kept(items: var): var {
        return Object.assign({ length: items.length }, items)
    }

    function fill() {
        // Rows stay when only what they say changes, as the real one's do.
        while (count > source.length)
            remove(count - 1)
        source.forEach((row, at) => {
            const all = Object.assign({ key: String(at), name: "", note: "", sign: "", boxed: false, spoken: "", current: "", progress: -1, indent: 0, value: 0,
                                        heading: false }, row, { buttons: kept(row.buttons ?? []), choices: kept(row.choices ?? []) })
            if (at < count)
                set(at, all)
            else
                append(all)
        })
    }

    function find(text: string, from: int): int {
        for (let step = 0; step < count; ++step) {
            const at = (from + 1 + step) % count
            if (get(at).name.toLowerCase().startsWith(text.toLowerCase()))
                return at
        }
        return -1
    }

    onSourceChanged: fill()
    Component.onCompleted: fill()
}
