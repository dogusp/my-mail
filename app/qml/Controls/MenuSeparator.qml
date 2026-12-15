import QtQuick
import QtQuick.Templates as T
import MyMail

// A line between groups of menu items: 1 px `border`, 4 px above and below (DESIGN §3.10).
T.MenuSeparator {
    id: control

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    padding: 0
    topPadding: Theme.menuSeparatorMargin
    bottomPadding: Theme.menuSeparatorMargin

    contentItem: Rectangle {
        implicitWidth: Theme.menuWidth - 2 * Theme.menuPadding
        implicitHeight: Theme.borderWidth
        color: Theme.border
    }

    Accessible.role: Accessible.Separator
}
