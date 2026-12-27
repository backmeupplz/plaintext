import AuthenticationServices
import CryptoKit
import SwiftUI

/// Plaintext in the system's AutoFill sheet (iPhone, iPad and Mac): logins,
/// passkeys, one-time codes (iOS 18, macOS 15) and the generator; on iPhone and iPad also a card's or an identity's
/// fields to insert (iOS 18) and saving a login after a sign-in (iOS 26.2). Nothing is handed out before Face ID /
/// Touch ID in this sheet, and the extension never writes the app's copies of the vaults: what it saves goes
/// to the server, where the app picks it up.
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

    @available(iOS 17, *)
    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier], requestParameters: ASPasskeyCredentialRequestParameters) {
        var p = AutoFillModel.PasskeyRequest(rp: requestParameters.relyingPartyIdentifier, allowed: requestParameters.allowedCredentials, clientDataHash: requestParameters.clientDataHash)
        if #available(iOS 18, macOS 15, *) { p.prf = .init(requestParameters.extensionInput?.prf) }
        show(.list(sites: serviceIdentifiers.map(\.identifier), passkeys: p))
    }

    @available(iOS 18, macOS 15, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        show(.codes(sites: serviceIdentifiers.map(\.identifier)))
    }

    /// Every secret waits for Face ID / Touch ID in the sheet, even one picked
    /// from the QuickType bar.
    @available(iOS 17, *)
    override func provideCredentialWithoutUserInteraction(for credentialRequest: ASCredentialRequest) {
        extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.userInteractionRequired.rawValue))
    }

    @available(iOS 17, *)
    override func prepareInterfaceToProvideCredential(for credentialRequest: ASCredentialRequest) {
        if let r = credentialRequest as? ASPasskeyCredentialRequest, let id = r.credentialIdentity as? ASPasskeyCredentialIdentity {
            show(.passkey(record: id.recordIdentifier ?? "", rp: id.relyingPartyIdentifier, credentialID: id.credentialID, clientDataHash: r.clientDataHash, prf: .init(r)))
        } else if #available(iOS 18, macOS 15, *), credentialRequest.type == .oneTimeCode {
            show(.code(record: credentialRequest.credentialIdentity.recordIdentifier ?? ""))
        } else {
            show(.login(record: credentialRequest.credentialIdentity.recordIdentifier ?? ""))
        }
    }

    #if os(iOS)
    // iOS 16, whose AutoFill has passwords only, asks through these two instead.
    override func provideCredentialWithoutUserInteraction(for credentialIdentity: ASPasswordCredentialIdentity) {
        extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.userInteractionRequired.rawValue))
    }

    override func prepareInterfaceToProvideCredential(for credentialIdentity: ASPasswordCredentialIdentity) {
        show(.login(record: credentialIdentity.recordIdentifier ?? ""))
    }

    /// AutoFill → Passwords in any text field's menu: a card's or an identity's field.
    @available(iOS 18, *)
    override func prepareInterfaceForUserChoosingTextToInsert() {
        show(.text)
    }

    /// The page a save is for: a URL as it is, a domain as its https page. None for an app with no website (an
    /// App ID): a login's websites can't name one, and read as a domain it could pass for some site's.
    @available(iOS 26.2, *)
    private static func page(_ s: ASCredentialServiceIdentifier) -> String? {
        switch s.type {
        case .URL: return s.identifier
        case .domain: return "https://\(s.identifier)"
        default: return nil
        }
    }

    /// Saving needs Face ID first, as filling does.
    @available(iOS 26.2, *)
    override func performWithoutUserInteractionIfPossible(savePasswordRequest: ASSavePasswordRequest) {
        let code = switch savePasswordRequest.event {
        // A password the system's generator just put in a form that isn't sent yet: the save that follows the
        // sign-up (or the form going away) asks then, not in the middle of filling it in.
        case .generatedPasswordFilled: ASExtensionError.userCanceled
        case _ where Self.page(savePasswordRequest.serviceIdentifier) == nil || savePasswordRequest.credential.password.isEmpty: ASExtensionError.failed
        default: ASExtensionError.userInteractionRequired
        }
        extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: code.rawValue))
    }

    /// A sign-in the system offers to save: Plaintext asks, as the extension and Android do.
    @available(iOS 26.2, *)
    override func prepareInterface(for savePasswordRequest: ASSavePasswordRequest) {
        // No password: there's nothing to save.
        guard let page = Self.page(savePasswordRequest.serviceIdentifier), !savePasswordRequest.credential.password.isEmpty else {
            return extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.failed.rawValue))
        }
        let c = savePasswordRequest.credential
        show(.save(page: page, username: c.user, password: c.password, asked: savePasswordRequest.event == .userInitiated))
    }
    #endif

    @available(iOS 17, *)
    override func prepareInterface(forPasskeyRegistration registrationRequest: ASCredentialRequest) {
        guard let r = registrationRequest as? ASPasskeyCredentialRequest, let id = r.credentialIdentity as? ASPasskeyCredentialIdentity,
              r.supportedAlgorithms.contains(.ES256)
        else {
            extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.failed.rawValue))
            return
        }
        show(.register(rp: id.relyingPartyIdentifier, user: id.userName, userHandle: id.userHandle, clientDataHash: r.clientDataHash, prf: .init(r)))
    }
}

#if os(iOS)
typealias Hosting = UIHostingController
#else
typealias Hosting = NSHostingController
#endif

@MainActor
final class AutoFillModel: ObservableObject {
    /// What the site wants PRF outputs for (iOS 18, macOS 15), as the salts the core takes.
    struct PRF {
        /// The site asked for PRF at all: a new passkey then says it can.
        var asked = false
        var any: [Data] = []
        /// For one passkey only, by its credential id, before `any`.
        var each: [Data: [Data]] = [:]

        func salts(_ credentialID: Data) -> [Data] { each[credentialID] ?? any }

        init() {}

        @available(iOS 18, macOS 15, *)
        init(_ input: ASAuthorizationPublicKeyCredentialPRFAssertionInput?) {
            asked = input != nil
            any = Self.salts(input?.inputValues)
            each = (input?.perCredentialInputValues ?? [:]).mapValues(Self.salts)
        }

        @available(iOS 17, *)
        init(_ request: ASPasskeyCredentialRequest) {
            self.init()
            guard #available(iOS 18, macOS 15, *) else { return }
            switch request.extensionInput {
            case .assertion(let i): self = PRF(i.prf)
            case .registration(let i):
                asked = i.prf != nil
                any = Self.salts(i.prf?.inputValues)
            case .none: break
            @unknown default: break
            }
        }

        @available(iOS 18, macOS 15, *)
        private static func salts(_ v: ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues?) -> [Data] {
            [v?.saltInput1, v?.saltInput2].compactMap { $0 }.map(webauthnPrfSalt)
        }
    }

    struct PasskeyRequest {
        var rp: String
        /// The site's own list of passkeys it accepts (empty: any of yours for it).
        var allowed: [Data]
        var clientDataHash: Data
        var prf = PRF()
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
        case passkey(record: String, rp: String, credentialID: Data, clientDataHash: Data, prf: PRF)
        case register(rp: String, user: String, userHandle: Data, clientDataHash: Data, prf: PRF)
        /// Pick a card's or an identity's field to insert into any text field.
        case text
        /// Save a login the system caught after a sign-in; `asked`: the person chose to save it (not only a form
        /// that went away).
        case save(page: String, username: String, password: String, asked: Bool)
    }

    let core = PlaintextApp(dir: AppGroup.dataDirectory().path, device: "AutoFill")
    let context: ASCredentialProviderExtensionContext
    var request = Request.list(sites: [], passkeys: nil)
    @Published var unlocked = false
    @Published var unlocking = false
    /// Signing in or saving a passkey: one at a time.
    @Published var busy = false
    /// The system has the sheet's answer: nothing more goes to it.
    @Published var finished = false
    /// Why the sheet can't go on (locked, nothing found, a failed save).
    @Published var problem: String?
    /// The server ended the only open sessions: unlocking again can't help.
    @Published var signedOut = false
    @Published var query = ""
    /// Where the person said the new passkey goes (`placesNow`).
    @Published var picked: PasskeyPlace?
    /// What saving does (`save_offer`), once caught up.
    @Published var saveOffer: SaveOffer?

    init(context: ASCredentialProviderExtensionContext) {
        self.context = context
        AppGroup.applyNewExact()
    }

    func unlock() async {
        guard !unlocked, !unlocking else { return }
        unlocking = true
        defer { unlocking = false }
        let reason: String
        switch request {
        case .register(let rp, _, _, _, _): reason = t("Save a passkey for {site}", ["site": rp])
        case .save: reason = t("Save login")
        default: reason = t("Fill from Plaintext")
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
                problem = t("This device was signed out of Plaintext. Open the app and sign in again.")
            }
        }
        // Picked from the QuickType bar or the passkey sheet: hand it over right
        // away, unless it was saved since the app's copies (it's on the server).
        switch request {
        case .login(let record), .code(let record):
            guard let (a, v, i) = Self.parse(record) else { return missing() }
            if (try? core.item(account: a, vault: v, id: i)) == nil { await caughtUp.value }
            fill(account: a, vault: v, item: i)
        case let .passkey(_, rp, credentialID, hash, prf):
            // By its credential id: the system records a passkey made here itself,
            // without the item it went into.
            let find = { self.core.passkeysFor(rpId: rp).first(where: { $0.credentialId == credentialID }) }
            if find() == nil { await caughtUp.value }
            guard let p = find() else { return missing(passkey: true) }
            await signIn(p, hash: hash, prf: prf)
        case let .save(page, username, password, asked):
            // From the server's latest: a stale copy would offer a new login for one saved since.
            await caughtUp.value
            guard !signedOut else { return }
            offerSave(page: page, username: username, password: password, asked: asked)
        default: break
        }
    }

    private static func parse(_ record: String) -> (String, String, String)? {
        let p = record.split(separator: "/").map(String.init)
        return p.count == 3 ? (p[0], p[1], p[2]) : nil
    }

    private func missing(passkey: Bool = false) {
        problem = problem ?? (passkey ? t("That passkey isn't in Plaintext any more.") : wantsCode ? t("That one-time code isn't in Plaintext any more.") : t("That login isn't in Plaintext any more."))
    }

    /// The lists or the save screens; the others hand their answer over unseen.
    var hasScreen: Bool {
        switch request {
        case .list, .codes, .register, .text: return true
        // Not when there was nothing to offer: back would be an empty sheet.
        case .save: return saveOffer != nil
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
            problem = t("Plaintext can't work out the one-time code for {title}. Check its setup in the app.", ["title": d.title])
            return
        }
        context.completeOneTimeCodeRequest(using: ASOneTimeCodeCredential(code: c.code), completionHandler: nil)
    }

    /// A new password, which goes into the app's generator history: the system may not offer to save the login.
    func fill(password: String) {
        core.recordGenerated(value: password, username: false, site: sites.first ?? "")
        context.completeRequest(withSelectedCredential: ASPasswordCredential(user: "", password: password))
    }

    func signIn(_ p: PasskeyInfo, hash: Data, prf: PRF) async {
        guard #available(iOS 17, *), !busy else { return }
        busy = true
        defer { busy = false }
        let core = core
        do {
            // Off the main thread: an imported passkey's sign count waits for the server.
            let a = try await Task.detached { try core.passkeyAssert(account: p.accountId, vault: p.vaultId, item: p.itemId, rpId: p.rpId, credentialId: p.credentialId, clientDataHash: hash, prfSalts: prf.salts(p.credentialId)) }.value
            let c = ASPasskeyAssertionCredential(userHandle: a.userHandle, relyingParty: p.rpId, signature: a.signature, clientDataHash: hash, authenticatorData: a.authenticatorData, credentialID: p.credentialId)
            if #available(iOS 18, macOS 15, *), let first = a.prf.first {
                c.extensionOutput = .init(prf: .init(first: SymmetricKey(data: first), second: a.prf.dropFirst().first.map { SymmetricKey(data: $0) }))
            }
            _ = await context.completeAssertionRequest(using: c)
        } catch {
            problem = Self.sheetError(error, saving: false)
        }
    }

    // MARK: Where a new passkey goes (DESIGN "Where it's saved")

    /// The site's logins and *New login*, or with a `query` every login matching it.
    private func places(_ query: String) -> [PasskeyPlace] {
        guard case let .register(rp, user, handle, _, _) = request else { return [] }
        return core.passkeyPlaces(rpId: rp, rpName: "", userName: user, userHandle: handle, query: query)
    }

    /// What to list, and where Save goes: what the person picked, else what's picked for them, which catching up may
    /// change. Picked, then searched past, it stays in sight.
    var placesNow: (list: [PasskeyPlace], place: PasskeyPlace?) {
        let found = places(query)
        guard let p = picked ?? (query.isEmpty ? found : places("")).first(where: \.picked) else { return (found, nil) }
        if let listed = found.first(where: { $0.key == p.key }) { return (found, listed) }
        return ([p] + found, p)
    }

    /// `place`: as the sheet showed it. Read afresh here, one a sync just changed could hold somebody it never named.
    func register(_ place: PasskeyPlace) async {
        guard #available(iOS 17, *), case let .register(rp, user, handle, hash, prf) = request, !busy else { return }
        busy = true
        defer { busy = false }
        let core = core
        do {
            // Off the main thread: it waits for the server.
            let r = try await Task.detached { try core.passkeyRegister(place: place, rpId: rp, rpName: "", userName: user, userHandle: handle, prfSalts: prf.any) }.value
            let c = ASPasskeyRegistrationCredential(relyingParty: rp, clientDataHash: hash, credentialID: r.credentialId, attestationObject: r.attestationObject)
            if #available(iOS 18, macOS 15, *), prf.asked {
                c.extensionOutput = .init(prf: r.prf.first.map { .init(first: SymmetricKey(data: $0), second: r.prf.dropFirst().first.map { SymmetricKey(data: $0) }) } ?? .supported)
            }
            _ = await context.completeRegistrationRequest(using: c)
        } catch {
            // The login or its vault changed since it was listed: it's picked again.
            if case PlaintextError.Invalid = error { (picked, query) = (nil, "") }
            problem = Self.sheetError(error, saving: true)
        }
    }

    /// `errorText` without the app's promises this sheet can't keep: a passkey
    /// save or sign-in that couldn't reach the server keeps nothing for later,
    /// and there's no password field here.
    private static func sheetError(_ e: Error, saving: Bool) -> String {
        switch e as? PlaintextError {
        case .some(.Network):
            return saving ? t("Couldn't reach your server, so the passkey wasn't saved. Try again when you're online.") : t("Couldn't reach your server. Try again when you're online.")
        case .some(.SignedOut): return t("Open Plaintext and sign in again.")
        default: return errorText(e)
        }
    }

    // MARK: Cards and identities

    /// Every card, then every identity.
    var profiles: [ItemSummary] { core.autofillProfiles(kind: "card") + core.autofillProfiles(kind: "identity") }

    /// What of `s` can go into a field, through the core's rules (`fill_profile`, as Android's Autofill and the
    /// extension fill it): never a card's PIN. `shown` hides a card's number but its last four, and its code.
    func fields(of s: ItemSummary) -> [(label: String, text: String, shown: String)] {
        let card: [(String, String)] = [("cc-name", t("Cardholder name")), ("cc-number", t("Number")), ("cc-exp", t("Expiry date")), ("cc-csc", t("Verification number"))]
        let address: [(String, String)] = [
            ("street-address", t("Address")), ("address-level2", t("City")), ("address-level1", t("State")), ("postal-code", t("Postal code")), ("country-name", t("Country")),
        ]
        let identity: [(String, String)] = [
            ("name", t("Full name")), ("given-name", t("First name")), ("family-name", t("Last name")), ("email", t("Email")), ("tel", t("Phone")),
            ("organization", t("Company")),
        ]
        let wanted = (s.kind == "card" ? card : identity) + address
        // The whole address in one line: a box for the street takes it all, and the parts follow on their own.
        let asked = wanted.map { ProfileField(token: $0.0, tag: $0.0 == "street-address" ? "textarea" : "input", inputType: "", placeholder: "", maxLength: 0, options: []) }
        // One at a time: beside the city's, the street's box would take only the street.
        guard let fills = try? asked.flatMap({ try core.fillProfile(account: s.accountId, vault: s.vaultId, id: s.id, fields: [$0]) }) else { return [] }
        return zip(wanted, fills).compactMap { w, f in
            let text = f.text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.joined(separator: ", ")
            guard !text.isEmpty else { return nil }
            let shown = w.0 == "cc-number" ? "•••• " + text.suffix(4) : w.0 == "cc-csc" ? "•••" : text
            return (w.1, text, shown)
        }
    }

    func insert(_ text: String) {
        #if os(iOS)
        guard #available(iOS 18, *), !finished else { return }
        finished = true
        context.completeRequest(withTextToInsert: text, completionHandler: nil)
        #endif
    }

    // MARK: Saving a login

    /// What to ask, or why there's nothing to: saved already, or no username and no single login it could be for
    /// (said only when the person asked to save it, as the extension offers nothing then).
    private func offerSave(page: String, username: String, password: String, asked: Bool) {
        if let o = core.saveOffer(page: page, username: username, password: password) {
            saveOffer = o
            return
        }
        // With a username, no offer means it's saved already (`save_offer`).
        let known = !username.isEmpty || core.loginsFor(page: page).contains { (try? core.item(account: $0.accountId, vault: $0.vaultId, id: $0.id))?.password == password }
        guard known else {
            guard asked else { return cancel() }
            problem = t("There's no single saved login on this site for that password.")
            return
        }
        completeSave()
    }

    func save() async {
        guard case let .save(page, username, password, _) = request, let o = saveOffer, !busy, !finished else { return }
        busy = true
        defer { busy = false }
        let core = core
        do {
            // Off the main thread: it waits for the server.
            try await Task.detached { try core.saveLogin(account: o.account, page: page, username: username, password: password) }.value
        } catch PlaintextError.Network {
            // Nothing is kept here for later (`local_first`).
            return problem = t("Couldn't reach your server, so the login wasn't saved. Try again when you're online.")
        } catch {
            return problem = Self.sheetError(error, saving: false)
        }
        // The system's suggestions are the provider's to keep (the app replaces them all when it next opens): after
        // the sheet is gone, since the store may not answer an extension at all (the simulator's never does).
        let mine = Set(core.loginsFor(page: page).map { "\($0.accountId)/\($0.vaultId)/\($0.id)" })
        let ids = core.autofillIdentities().filter { $0.credentialId.isEmpty && !$0.oneTimeCode && mine.contains("\($0.accountId)/\($0.vaultId)/\($0.itemId)") }.map {
            ASPasswordCredentialIdentity(serviceIdentifier: ASCredentialServiceIdentifier(identifier: $0.host, type: .domain), user: $0.user, recordIdentifier: "\($0.accountId)/\($0.vaultId)/\($0.itemId)")
        }
        completeSave {
            guard !ids.isEmpty else { return }
            Task {
                // A store that can't add to its list would replace all of it with these until the app opens.
                let state = await ASCredentialIdentityStore.shared.state()
                guard state.isEnabled, state.supportsIncrementalUpdates else { return }
                try? await ASCredentialIdentityStore.shared.saveCredentialIdentities(ids)
            }
        }
    }

    /// `then`: work to do once the system has the answer.
    private func completeSave(then: @escaping @Sendable () -> Void = {}) {
        #if os(iOS)
        guard #available(iOS 26.2, *), !finished else { return }
        finished = true
        context.completeSavePasswordRequest { _ in then() }
        #endif
    }

    func cancel() {
        guard !finished else { return }
        finished = true
        context.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: ASExtensionError.userCanceled.rawValue))
    }
}

extension PasskeyPlace {
    /// Two accounts can open the same vault.
    var key: String { "\(account)/\(vault)/\(item)" }
}
