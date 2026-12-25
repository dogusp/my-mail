import QtQml
import QtQml.Models

// A stand-in for the core's `Folders` list model (ARCHITECTURE §9.3) in the QML tests: the pane's
// rows in order, without what is collapsed. It opens, collapses and changes favourites the way the
// contract says the core does. Its fixture names are the approved board's.
ListModel {
    id: model

    property int currentRow: -1
    property bool hasFavourites: false
    property var calls: []
    // The whole tree, collapsed rows too; `rebuild` puts the visible part in the model.
    property var tree: []
    property var favourites: []
    property string openKey

    signal revealRequested(int row)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function openRow(row: int) {
        record("openRow " + row)
        if (row < 0 || row >= count)
            return
        const key = get(row).key
        const kind = get(row).kind
        if (kind !== "favourite" && kind !== "folder" && kind !== "label")
            return
        openKey = key
        for (let at = 0; at < count; ++at)
            setProperty(at, "current", at === row)
        currentRow = row
    }

    function setExpanded(row: int, expanded: bool) {
        record("setExpanded " + row + " " + expanded)
        const key = get(row).key
        const node = tree.find(node => node.key === key)
        node.expanded = expanded
        setProperty(row, "expanded", expanded)
        setProperty(row, "count", node.kind === "account" && !expanded ? node.closedCount : node.count ?? "")
        if (expanded) {
            const inside = visibleRows().filter(entry => entry.path.includes(key))
            inside.forEach((entry, step) => insert(row + 1 + step, entry))
        } else {
            while (row + 1 < count && get(row + 1).path.split("/").includes(key))
                remove(row + 1, 1)
        }
        findCurrent()
    }

    function setFavourite(row: int, favourite: bool) {
        record("setFavourite " + row + " " + favourite)
        const target = get(row).target
        favourites = favourite ? favourites.concat([target]) : favourites.filter(key => key !== target)
        rebuild()
    }

    function favouriteAction(row: int): string {
        const entry = get(row)
        if (!entry || ["account", "loading", "heading", "label"].includes(entry.kind))
            return ""
        // The three every user has stay.
        if (["all", "flagged", "all-drafts"].includes(entry.target))
            return ""
        return favourites.includes(entry.target) ? "remove" : "add"
    }

    function showAccount(accountId: string) {
        record("showAccount " + accountId)
    }

    function accountOf(row: int): string {
        return row >= 0 && row < count ? get(row).account : ""
    }

    function parentRow(row: int): int {
        if (row < 0 || row >= count || get(row).kind === "favourite")
            return -1
        const parent = get(row).path.split("/").slice(-1)[0]
        for (let at = row - 1; at >= 0; --at) {
            if (parent.length > 0 && get(at).key === parent)
                return at
        }
        return -1
    }

    function nextRow(row: int, step: int): int {
        for (let at = row + step; at >= 0 && at < count; at += step) {
            if (get(at).kind !== "loading" && get(at).kind !== "heading")
                return at
        }
        return -1
    }

    // --- The stand-in's own ------------------------------------------------------------------

    // The core opens a folder by itself ("Go to Inbox").
    function goTo(row: int) {
        openRow(row)
        revealRequested(row)
    }

    function entry(node: var, kind: string): var {
        const open = node.expanded ?? false
        const shownCount = kind === "account" && !open ? node.closedCount ?? "" : node.count ?? ""
        return { key: kind === "favourite" ? "fav-" + node.key : node.key, target: node.key,
                 path: kind === "favourite" ? "" : node.path ?? "", account: node.account, kind: kind,
                 name: node.name ?? "",
                 provider: node.provider ?? "", depth: node.depth ?? 0, count: shownCount,
                 countUnread: shownCount.length > 0 && !(node.total ?? false),
                 expandable: kind !== "favourite" && (node.expandable ?? false), expanded: open,
                 needsSignIn: node.needsSignIn ?? false, current: false, colour: node.colour ?? "",
                 spokenName: (node.name ?? "Getting the folders") + (shownCount ? ", " + shownCount
                             + (node.total ? "" : " unread") : "") }
    }

    function visibleRows(): var {
        const closed = tree.filter(node => node.expandable && !node.expanded).map(node => node.key)
        return tree.filter(node => node.kind !== "shortcut" && !(node.path ?? "").split("/").some(key => closed.includes(key)))
                   .map(node => entry(node, node.kind))
    }

    function rebuild() {
        clear()
        for (const key of favourites)
            append(entry(tree.find(node => node.key === key), "favourite"))
        hasFavourites = favourites.length > 0
        for (const shown of visibleRows())
            append(shown)
        findCurrent()
    }

    function findCurrent() {
        let found = -1
        for (let at = 0; at < count; ++at) {
            const here = get(at).key === openKey
            setProperty(at, "current", here)
            if (here)
                found = at
        }
        currentRow = found
    }

    // The approved board's pane. `state` "loading" has no folders for Personal yet, "first-load" has
    // none at all, "needs-sign-in" has Work's sign-in broken.
    function fill(state: string) {
        const lost = state === "needs-sign-in"
        const waiting = state === "first-load"
        const rows = [
            { key: "all", kind: "shortcut", account: "", name: "All inboxes", count: "10" },
            { key: "flagged", kind: "shortcut", account: "", name: "Flagged", count: "4", total: true },
            { key: "all-drafts", kind: "shortcut", account: "", name: "Drafts", count: "2", total: true },
            { key: "work", account: "a1", kind: "account", name: "Work", provider: "Microsoft 365",
              expandable: true, expanded: true, needsSignIn: lost, closedCount: "7" }]
        const folder = (key, name, count, more) => rows.push(Object.assign(
            { key: key, path: "work", account: "a1", kind: "folder", name: name, count: count }, more ?? {}))
        if (waiting) {
            rows.push({ key: "work-loading", path: "work", account: "a1", kind: "loading" })
        } else {
            folder("inbox", "Inbox", "7")
            folder("drafts", "Drafts", "2", { total: true })
            folder("sent", "Sent Items", "")
            folder("archive", "Archive", "")
            folder("deleted", "Deleted Items", "")
            folder("junk", "Junk Email", "1")
            folder("projects", "Projects", "2", { expandable: true, expanded: true })
            folder("atlas", "Atlas", "2", { path: "work/projects", depth: 1 })
            folder("harbour", "Harbour", "", { path: "work/projects", depth: 1 })
            folder("receipts", "Receipts", "")
        }
        if (!waiting)
            rows.push({ key: "personal", account: "a2", kind: "account", name: "Personal",
                        provider: "Outlook.com", expandable: true, expanded: state === "loading",
                        closedCount: "3" })
        if (state === "loading")
            rows.push({ key: "personal-loading", path: "personal", account: "a2", kind: "loading" })
        else if (!waiting)
            rows.push({ key: "home-inbox", path: "personal", account: "a2", kind: "folder", name: "Inbox", count: "3" },
                      { key: "home-sent", path: "personal", account: "a2", kind: "folder", name: "Sent Items" })
        // Gmail's labels are under its folders.
        if (state === "labels") {
            const label = (key, name, colour, more) => rows.push(Object.assign(
                { key: key, path: "personal", account: "a2", kind: "label", name: name, colour: colour }, more ?? {}))
            rows.find(node => node.key === "personal").expanded = true
            rows.push({ key: "labels", path: "personal", account: "a2", kind: "heading", name: "Labels" })
            label("family", "Family", "green", { count: "2" })
            label("travel", "Travel", "blue")
            label("norway", "Norway", "", { path: "personal/travel", depth: 1 })
        }
        tree = rows
        favourites = waiting ? [] : ["all", "flagged", "all-drafts"]
        openKey = waiting ? "" : "inbox"
        rebuild()
        calls = []
    }

    Component.onCompleted: fill("")
}
