import AuthenticationServices
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// A security key asked through Apple's API (USB-C or Lightning on the iPhone and iPad, NFC on the iPhone, USB on the Mac; DESIGN
/// "Where security keys work"). Apple lets an app name only its associated domains as the RP ID (`webcredentials:`
/// in Plaintext.entitlements and Plaintext-iOS.entitlements, confirmed by the server's apple-app-site-association),
/// and its clientDataJSON then carries the origin `https://<RP ID>`, which the server accepts from its own host.
/// So it works for Plaintext Cloud, adding a key and signing in; for any other server the iPhone uses NFC (`NfcKey`),
/// the Mac USB (the ffi's `usb_key_*`), and the iPad the approval page.
@MainActor
enum SecurityKey {
    /// The app's associated domains: keep in step with the entitlements.
    static let domains: Set<String> = ["vault.getplaintext.org"]

    /// Making a credential can skip the keys already added (`excludedCredentials`).
    static var skipsAdded: Bool {
        if #available(iOS 17.4, macOS 14.4, *) { return true }
        return false
    }

    /// The account's server is one of them, over https on the default port (the origin Apple's API reports has none).
    static func covers(_ known: KnownAccount) -> Bool {
        var host = known.host.lowercased().split(separator: "/").first.map(String.init) ?? ""
        if host.hasSuffix(":443") { host.removeLast(4) }
        return known.server.lowercased().hasPrefix("https://") && domains.contains(host)
    }

    /// Apple's API can answer this sign-in: its RP ID is one of the domains, and the origin the server expects (the
    /// one in the ffi's clientDataJSON, from the address as typed) is the `https://<RP ID>` Apple's carries.
    static func covers(_ r: PendingKeyRequest) -> Bool {
        let origin = (try? JSONSerialization.jsonObject(with: r.clientData) as? [String: Any])?["origin"] as? String
        return domains.contains(r.rpId) && origin == "https://\(r.rpId)"
    }

    /// The challenge inside a clientDataJSON the ffi made, which Apple's API wants by itself.
    static func challenge(in clientData: Data) throws -> Data {
        let bad = PlaintextError.Invalid(message: "the security key's answer is malformed")
        guard let o = try? JSONSerialization.jsonObject(with: clientData) as? [String: Any], var c = o["challenge"] as? String else { throw bad }
        c = c.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        c += String(repeating: "=", count: (4 - c.count % 4) % 4)
        guard let d = Data(base64Encoded: c) else { throw bad }
        return d
    }

    /// Makes a credential for `rpId` (not a passkey: it stays on the server's list only) and returns its
    /// attestation object. The key asks for its PIN through the system's prompt if it has one.
    static func register(rpId: String, userId: Data, userName: String, exclude: [Data]) async throws -> Data {
        let p = ASAuthorizationSecurityKeyPublicKeyCredentialProvider(relyingPartyIdentifier: rpId)
        var challenge = Data(count: 32)
        _ = challenge.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!) }
        let r = p.createCredentialRegistrationRequest(challenge: challenge, displayName: userName, name: userName, userID: userId)
        r.credentialParameters = [ASAuthorizationPublicKeyCredentialParameters(algorithm: .ES256)]
        r.attestationPreference = .none
        r.residentKeyPreference = .discouraged
        r.userVerificationPreference = .discouraged
        if #available(iOS 17.4, macOS 14.4, *) {
            r.excludedCredentials = exclude.map { ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor(credentialID: $0, transports: ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor.Transport.allSupported) }
        }
        guard let c = try await perform(r) as? ASAuthorizationSecurityKeyPublicKeyCredentialRegistration, let att = c.rawAttestationObject else {
            throw PlaintextError.Invalid(message: "the security key's answer is malformed")
        }
        return att
    }

    struct Assertion {
        let credentialId: Data
        let authData: Data
        let signature: Data
        /// What the key signed: the system's clientDataJSON, not one the app made.
        let clientData: Data
    }

    /// Signs `challenge` for `rpId` with one of `allowed`.
    static func assert(rpId: String, challenge: Data, allowed: [Data]) async throws -> Assertion {
        let p = ASAuthorizationSecurityKeyPublicKeyCredentialProvider(relyingPartyIdentifier: rpId)
        let r = p.createCredentialAssertionRequest(challenge: challenge)
        r.allowedCredentials = allowed.map { ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor(credentialID: $0, transports: ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor.Transport.allSupported) }
        r.userVerificationPreference = .discouraged
        guard let c = try await perform(r) as? ASAuthorizationSecurityKeyPublicKeyCredentialAssertion else {
            throw PlaintextError.Invalid(message: "the security key's answer is malformed")
        }
        return Assertion(credentialId: c.credentialID, authData: c.rawAuthenticatorData, signature: c.signature, clientData: c.rawClientDataJSON)
    }

    /// The person closed the system's prompt.
    static func cancelled(_ e: Error) -> Bool { (e as? ASAuthorizationError)?.code == .canceled }

    /// The words for what went wrong, as the other apps say them.
    static func text(_ e: Error) -> String {
        guard let a = e as? ASAuthorizationError else { return errorText(e) }
        if #available(iOS 18, macOS 15, *), a.code == .matchedExcludedCredential {
            return "That security key is already one this account signs in with."
        }
        switch a.code {
        case .canceled: return "Cancelled. Try again when your key is at hand."
        case .notInteractive, .notHandled: return "The security key prompt didn't open. Try again."
        // Also an app whose associated domain Apple hasn't confirmed (a test build).
        default: return "The security key didn't answer. Try again."
        }
    }

    private static func perform(_ r: ASAuthorizationRequest) async throws -> ASAuthorizationCredential {
        let d = Delegate()
        let c = ASAuthorizationController(authorizationRequests: [r])
        c.delegate = d
        c.presentationContextProvider = d
        return try await withCheckedThrowingContinuation { k in
            // The controller holds its delegate weakly: the delegate keeps both until the answer.
            d.controller = c
            d.done = { k.resume(with: $0) }
            d.me = d
            c.performRequests()
        }
    }

    private final class Delegate: NSObject, ASAuthorizationControllerDelegate, ASAuthorizationControllerPresentationContextProviding {
        var done: ((Result<ASAuthorizationCredential, Error>) -> Void)?
        var controller: ASAuthorizationController?
        var me: Delegate?

        private func finish(_ r: Result<ASAuthorizationCredential, Error>) {
            done?(r)
            (done, controller, me) = (nil, nil, nil)
        }

        func authorizationController(controller: ASAuthorizationController, didCompleteWithAuthorization a: ASAuthorization) {
            finish(.success(a.credential))
        }

        func authorizationController(controller: ASAuthorizationController, didCompleteWithError e: Error) {
            finish(.failure(e))
        }

        func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor {
            #if os(iOS)
            let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            return scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.first.map { UIWindow(windowScene: $0) } ?? UIWindow()
            #else
            return NSApp.keyWindow ?? NSApp.windows.first ?? NSWindow()
            #endif
        }
    }
}
