import QtQuick
import QtTest
import MyMail

// Prints every number and colour Theme holds, in each mode DESIGN.md's tables distinguish, as
// one `THEME-TOKENS <mode> <json>` line. app/tests/qml.rs (`theme_matches_design`) reads these
// lines and compares them with the token tables of docs/DESIGN.md §2, so Theme and the design
// cannot drift apart.
TestCase {
    id: testCase

    name: "ThemeTokens"

    function cleanup() {
        Session.reset()
    }

    function isColour(value) {
        return value !== null && typeof value === "object" && "hslHue" in value && "a" in value
    }

    function dump() {
        const tokens = {}
        for (const key in Theme) {
            const value = Theme[key]
            if (typeof value === "number")
                tokens[key] = value
            else if (isColour(value))
                tokens[key] = String(value)
        }
        // DESIGN.md names easing curves; their numbers are Qt's.
        tokens["Easing.OutCubic"] = Easing.OutCubic
        tokens["Easing.InCubic"] = Easing.InCubic
        return tokens
    }

    function test_dump_data() {
        return [
            { tag: "light comfortable", dark: false, compact: false },
            { tag: "dark comfortable", dark: true, compact: false },
            { tag: "light compact", dark: false, compact: true },
            { tag: "dark compact", dark: true, compact: true }
        ]
    }

    function test_dump(data) {
        Session.dark = data.dark
        Session.compactDensity = data.compact
        const tokens = dump()
        verify(Object.keys(tokens).length > 100, "Theme has its tokens")
        console.info("THEME-TOKENS " + data.tag.replace(" ", "-") + " " + JSON.stringify(tokens))
    }
}
