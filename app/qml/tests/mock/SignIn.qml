import QtQml

// A stand-in for the core's `SignIn` object (ARCHITECTURE §9.2) in the QML tests: the same
// properties, invokables and state names. It records every call in `calls` and moves between
// states the way the contract says the core does, so tests can drive the card through all of
// them. Its fixture data uses only example.com addresses.
QtObject {
    property string state: "first-start"
    property bool linkReady: true
    property bool autoRetry: false
    property string authorizeUrl: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=31fc2592-a617-428d-94d9-d556bbd1859e&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A49152&scope=offline_access%20Mail.ReadWrite%20Mail.Send%20MailboxSettings.ReadWrite&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&state=af0ifjsldkj"
    property string clientId: "31fc2592-a617-428d-94d9-d556bbd1859e"
    property string errorSummary: "AADSTS53003 · Access blocked by Conditional Access"
    property string details: "token endpoint: HTTP 500\nerror: server_error\nAADSTS50000: There was an error issuing a token.\ntrace id: 6f1c…e42a · correlation id: 0b9d…71c3\n2026-12-15 13:42:07 UTC"
    property string accountName: "Alex Morgan"
    property string accountAddress: "alex.morgan@example.com"
    property string accountInitials: "AM"
    property string accountKind: "Work"
    // The message for the IT team, its words as the real object has them (one place: Rust).
    readonly property string consentLead: "Hello, I would like to use my-mail, a free and open-source mail program, with my work account. It needs an administrator's approval in Microsoft Entra ID, once for our organisation. You can read what it asks for and approve it here:"
    property string consentLink: "https://login.microsoftonline.com/organizations/adminconsent?client_id=" + clientId
    readonly property string consentAsks: "It signs me in and keeps me signed in, and reads my profile. It reads and writes my mail, calendar and contacts, sends mail as me, changes my mailbox settings, and finds names and addresses in our directory. It acts only for the person who signs in. The mail goes from Microsoft to that person's computer and nowhere else."
    readonly property string consentIdLabel: "Application (client) ID: "
    readonly property string consentClose: "Source code: github.com/dogusp/my-mail\nThank you."
    property string consentMessage: [consentLead, consentLink, consentAsks, consentIdLabel + clientId, consentClose].join("\n")
    // What the last copy invokable put on the clipboard (the real core writes the clipboard).
    property string copied
    property var calls: []
    // The id "Go to it" reports (the stand-in's own; the core knows the account).
    property string shownAccountId: "a1"

    signal finished(string accountId)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function start() {
        record("start")
        state = "waiting"
    }
    function signInAgain(accountId: string) {
        record("signInAgain " + accountId)
        state = "waiting"
    }
    function allowImport(accountId: string, what: string) {
        record("allowImport " + accountId + " " + what)
        state = "waiting"
    }
    function startWith(client: string, tenant: string) {
        record("startWith " + client + " " + tenant)
        state = "waiting"
    }
    function cancel() {
        record("cancel")
        state = "first-start"
    }
    function openAgain() {
        record("openAgain")
        state = "waiting"
    }
    function tryAgain() {
        record("tryAgain")
        state = "waiting"
    }
    function goToAccount() {
        record("goToAccount")
        if (state === "already-here")
            finished(shownAccountId)
    }
    function continueSignIn() {
        record("continueSignIn")
    }
    function copyLink() {
        record("copyLink")
        if (linkReady)
            copied = authorizeUrl
    }
    function copyErrorSummary() {
        record("copyErrorSummary")
        copied = errorSummary
    }
    function copyDetails() {
        record("copyDetails")
        copied = details
    }
    function copyConsentMessage() {
        record("copyConsentMessage")
        copied = consentMessage
    }

    // The core's checks, as the contract states them: a client id is a GUID; a tenant is a GUID
    // or a domain name.
    readonly property string idProblem: "This doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
    readonly property var guid: /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/
    readonly property var domain: /^(?=.{1,253}$)([A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.)+[A-Za-z]{2,63}$/

    function clientIdProblem(text: string): string {
        return guid.test(text.trim()) ? "" : idProblem
    }
    function tenantProblem(text: string): string {
        const value = text.trim()
        return guid.test(value) || domain.test(value) ? "" : idProblem
    }
}
