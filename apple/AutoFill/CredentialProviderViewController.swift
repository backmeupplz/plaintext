import AuthenticationServices
import SwiftUI

/// Plaintext in the system's AutoFill sheet (iPhone, iPad and Mac): logins,
/// passkeys, one-time codes (iOS 18, macOS 15) and the generator. Nothing is handed out before Face ID / Touch ID
/// in this sheet, and the extension never writes the app's copies of the vaults.
final class CredentialProviderViewController: ASCredentialProviderViewController {
    private lazy var model = AutoFillModel(context: extensionContext)

    private func show(_ request: AutoFillModel.Request) {
        model.request = request
        let host = Hosting(rootView: AutoFillView(model: model))
        addChild(host)
        host.view.frame = view.bounds
        #if os(iOS)
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(host.view)
        host.didMove(toParent: self)
        #else
        host.view.autoresizingMask = [.width, .height]
        view.addSubview(host.view)
        preferredContentSize = NSSize(width: 420, height: 560)
        #endif
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        show(.list(sites: serviceIdentifiers.map(\.identifier), passkeys: nil))
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier], requestParameters: ASPasskeyCredentialRequestParameters) {
        let p = AutoFillModel.PasskeyRequest(rp: requestParameters.relyingPartyIdentifier, allowed: requestParameters.allowedCredentials, clientDataHash: requestParameters.clientDataHash)
        show(.list(sites: serviceIdentifiers.map(\.identifier), passkeys: p))
    }

    @available(iOS 18, macOS 15, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        show(.codes(sites: serviceIdentifiers.map(\.identifier)))
    }

    /// Every secret waits for Face ID / Touch ID in the sheet, even one picked
    /// from the QuickType bar.
    override func provideCredentialWithoutUserInteraction(for credentialRequest: ASCredentialRequest) {
        extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.userInteractionRequired.rawValue))
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: ASCredentialRequest) {
        if let r = credentialRequest as? ASPasskeyCredentialRequest, let id = r.credentialIdentity as? ASPasskeyCredentialIdentity {
            show(.passkey(record: id.recordIdentifier ?? "", rp: id.relyingPartyIdentifier, credentialID: id.credentialID, clientDataHash: r.clientDataHash))
        } else if #available(iOS 18, macOS 15, *), credentialRequest.type == .oneTimeCode {
            show(.code(record: credentialRequest.credentialIdentity.recordIdentifier ?? ""))
        } else {
            show(.login(record: credentialRequest.credentialIdentity.recordIdentifier ?? ""))
        }
    }

    override func prepareInterface(forPasskeyRegistration registrationRequest: ASCredentialRequest) {
        guard let r = registrationRequest as? ASPasskeyCredentialRequest, let id = r.credentialIdentity as? ASPasskeyCredentialIdentity,
              r.supportedAlgorithms.contains(.ES256)
        else {
            extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.failed.rawValue))
            return
        }
        show(.register(rp: id.relyingPartyIdentifier, user: id.userName, userHandle: id.userHandle, clientDataHash: r.clientDataHash))
    }
}

#if os(iOS)
typealias Hosting = UIHostingController
#else
typealias Hosting = NSHostingController
#endif

@MainActor
final class AutoFillModel: ObservableObject {
    struct PasskeyRequest {
        var rp: String
        /// The site's own list of passkeys it accepts (empty: any of yours for it).
        var allowed: [Data]
        var clientDataHash: Data
    }

    enum Request {
        /// Pick a login, or a passkey when the site asked for one.
        case list(sites: [String], passkeys: PasskeyRequest?)
        /// Pick a one-time code.
        case codes(sites: [String])
        /// A login picked from the QuickType bar.
        case login(record: String)
        /// A one-time code picked from the QuickType bar.
        case code(record: String)
        /// A passkey picked from the system's sheet.
        case passkey(record: String, rp: String, credentialID: Data, clientDataHash: Data)
        case register(rp: String, user: String, userHandle: Data, clientDataHash: Data)
    }

    let core = PlaintextApp(dir: AppGroup.dataDirectory().path, device: "AutoFill")
    let context: ASCredentialProviderExtensionContext
    var request = Request.list(sites: [], passkeys: nil)
    @Published var unlocked = false
    @Published var unlocking = false
    /// Signing in or saving a passkey: one at a time.
    @Published var busy = false
    /// Why the sheet can't go on (locked, nothing found, a failed save).
    @Published var problem: String?
    /// The server ended the only open sessions: unlocking again can't help.
    @Published var signedOut = false
    @Published var query = ""

    init(context: ASCredentialProviderExtensionContext) {
        self.context = context
    }

    func unlock() async {
        guard !unlocked, !unlocking else { return }
        unlocking = true
        defer { unlocking = false }
        let reason: String
        switch request {
        case .register(let rp, _, _, _): reason = "Save a passkey for \(rp)"
        default: reason = "Fill from Plaintext"
        }
        problem = await AppGroup.unlock(core, reason: reason)
        unlocked = problem == nil
        guard unlocked else { return }
        // The list shows from this device's copies right away, and again once caught up.
        let caughtUp = Task {
            await AppGroup.catchUp(core)
            objectWillChange.send()
            if !core.isUnlocked() {
                unlocked = false
                signedOut = true
                problem = "This device was signed out of Plaintext. Open the app and sign in again."
            }
        }
        // Picked from the QuickType bar or the passkey sheet: hand it over right
        // away, unless it was saved since the app's copies (it's on the server).
        switch request {
        case .login(let record), .code(let record):
            guard let (a, v, i) = Self.parse(record) else { return missing() }
            if (try? core.item(account: a, vault: v, id: i)) == nil { await caughtUp.value }
            fill(account: a, vault: v, item: i)
        case let .passkey(_, rp, credentialID, hash):
            // By its credential id: the system records a passkey made here itself,
            // without the item it went into.
            let find = { self.core.passkeysFor(rpId: rp).first(where: { $0.credentialId == credentialID }) }
            if find() == nil { await caughtUp.value }
            guard let p = find() else { return missing("passkey") }
            await signIn(p, hash: hash)
        default: break
        }
    }

    private static func parse(_ record: String) -> (String, String, String)? {
        let p = record.split(separator: "/").map(String.init)
        return p.count == 3 ? (p[0], p[1], p[2]) : nil
    }

    private func missing(_ what: String? = nil) {
        problem = problem ?? "That \(what ?? (wantsCode ? "one-time code" : "login")) isn't in Plaintext any more."
    }

    /// The lists or the save screen; the others hand their answer over unseen.
    var hasScreen: Bool {
        switch request {
        case .list, .codes, .register: return true
        case .login, .code, .passkey: return false
        }
    }

    /// A one-time code to fill, not a password.
    var wantsCode: Bool {
        switch request {
        case .codes, .code: return true
        default: return false
        }
    }

    // MARK: Lists

    var sites: [String] {
        switch request {
        case .list(let s, _), .codes(let s): return s
        default: return []
        }
    }

    var passkeyRequest: PasskeyRequest? {
        if case .list(_, let p) = request { return p }
        return nil
    }

    /// Passkeys the site asked for, or every one saved for it.
    var passkeys: [PasskeyInfo] {
        guard let p = passkeyRequest else { return [] }
        return core.passkeysFor(rpId: p.rp).filter { p.allowed.isEmpty || p.allowed.contains($0.credentialId) }
    }

    /// What can fill this field: a password, or a one-time code.
    private func fills(_ s: ItemSummary) -> Bool { wantsCode ? s.hasTotp : s.hasPassword }

    /// Logins saved for the page's site that can fill it.
    var suggested: [ItemSummary] {
        var seen = Set<String>()
        return sites.flatMap { core.loginsFor(page: $0) }.filter { fills($0) && seen.insert("\($0.accountId)/\($0.vaultId)/\($0.id)").inserted }
    }

    /// Every item that can fill it, matching the search.
    var all: [ItemSummary] {
        core.items(account: nil, vault: nil, query: query, archived: false).filter(fills)
    }

    // MARK: Answers

    func fill(account: String, vault: String, item: String) {
        // Not one archived or trashed since the QuickType list was made.
        // (`archived` on a trashed item says whether it was archived before, so `trashed` counts too.)
        guard let d = try? core.item(account: account, vault: vault, id: item), !d.archived, d.trashed == 0 else { return missing() }
        guard wantsCode else {
            return context.completeRequest(withSelectedCredential: ASPasswordCredential(user: d.username, password: d.password))
        }
        guard #available(iOS 18, macOS 15, *), !d.totp.isEmpty else { return missing() }
        guard let c = totpCode(spec: d.totp) else {
            problem = "Plaintext can't work out the one-time code for \(d.title). Check its setup in the app."
            return
        }
        context.completeOneTimeCodeRequest(using: ASOneTimeCodeCredential(code: c.code), completionHandler: nil)
    }

    func fill(password: String) {
        context.completeRequest(withSelectedCredential: ASPasswordCredential(user: "", password: password))
    }

    func signIn(_ p: PasskeyInfo, hash: Data) async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        let core = core
        do {
            // Off the main thread: an imported passkey's sign count waits for the server.
            let a = try await Task.detached { try core.passkeyAssert(account: p.accountId, vault: p.vaultId, item: p.itemId, rpId: p.rpId, credentialId: p.credentialId, clientDataHash: hash) }.value
            _ = await context.completeAssertionRequest(using: ASPasskeyAssertionCredential(userHandle: a.userHandle, relyingParty: p.rpId, signature: a.signature, clientDataHash: hash, authenticatorData: a.authenticatorData, credentialID: p.credentialId))
        } catch {
            problem = Self.sheetError(error, saving: false)
        }
    }

    func register() async {
        guard case let .register(rp, user, handle, hash) = request, !busy else { return }
        busy = true
        defer { busy = false }
        let core = core
        do {
            // Off the main thread: it waits for the server.
            let r = try await Task.detached { try core.passkeyRegister(account: nil, rpId: rp, rpName: "", userName: user, userHandle: handle) }.value
            _ = await context.completeRegistrationRequest(using: ASPasskeyRegistrationCredential(relyingParty: rp, clientDataHash: hash, credentialID: r.credentialId, attestationObject: r.attestationObject))
        } catch {
            problem = Self.sheetError(error, saving: true)
        }
    }

    /// `errorText` without the app's promises this sheet can't keep: a passkey
    /// save or sign-in that couldn't reach the server keeps nothing for later,
    /// and there's no password field here.
    private static func sheetError(_ e: Error, saving: Bool) -> String {
        switch e as? PlaintextError {
        case .some(.Network):
            return saving ? "Couldn't reach your server, so the passkey wasn't saved. Try again when you're online." : "Couldn't reach your server. Try again when you're online."
        case .some(.SignedOut): return "Open Plaintext and sign in again."
        default: return errorText(e)
        }
    }

    func cancel() {
        context.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.userCanceled.rawValue))
    }
}
