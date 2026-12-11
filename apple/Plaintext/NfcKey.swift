#if os(iOS)
import CoreNFC
import Foundation
import YubiKit

/// A security key over NFC on the iPhone, for any server Apple's API can't name (`SecurityKey`): CTAP2 through Yubico's
/// YubiKit, which selects the FIDO application (AID A0000006472F0001, listed in Info.plist), so any FIDO2 NFC key works,
/// not only a YubiKey. The app builds what the key signs (`signinKeyRequest`, `signinKeyProof`), as the Android app
/// does, and signs in with the ffi's `pendingKeyRequest`. Each step takes its own tap: over NFC a key counts one touch each time it's powered up.
enum NfcKey {
    /// An iPhone with an NFC reader (no iPad has one).
    static var available: Bool { NFCTagReaderSession.readingAvailable }

    /// A new credential for the server's RP ID (not stored on the key): its authenticatorData. `exclude`: the account's
    /// keys already, so the same key isn't added twice. `pin`: the key's own PIN, when it has one.
    static func register(_ r: SigninKeyRequest, exclude: [Data], pin: String?) async throws -> Data {
        try await tap("Hold your security key to the top of your iPhone (1 of 2).") { s in
            let p = CTAP2.MakeCredential.Parameters(
                clientDataHash: r.clientDataHash, rp: .init(id: r.rpId), user: .init(id: r.userId, name: r.userName, displayName: r.userName),
                pubKeyCredParams: [.es256, .edDSA], excludeList: exclude.isEmpty ? nil : exclude.map { .init(id: $0) }, rk: false)
            let token = try await token(s, pin: pin, permission: .makeCredential, rpId: r.rpId)
            return try await s.makeCredential(parameters: p, token: token).value.authenticatorData.rawData
        }
    }

    /// The new credential's answer to `proof`: its authenticatorData and signature.
    static func prove(rpId: String, proof: SigninKeyProof, pin: String?) async throws -> SigninKeyAnswer {
        try await tap("Hold your security key to your iPhone once more (2 of 2).") { s in
            let p = CTAP2.GetAssertion.Parameters(rpId: rpId, clientDataHash: proof.clientDataHash, allowList: [.init(id: proof.credentialId)])
            let token = try await token(s, pin: pin, permission: .getAssertion, rpId: rpId)
            let a = try await s.getAssertion(parameters: p, token: token).value
            return SigninKeyAnswer(authData: a.authenticatorData.rawData, signature: a.signature)
        }
    }

    /// An answer to a waiting sign-in from whichever of `r`'s credentials the key holds: that credential,
    /// authenticatorData and signature. `pin` only once the key said it wants it for every use (`.puatRequired`).
    static func signIn(_ r: PendingKeyRequest, pin: String?) async throws -> (id: Data, authData: Data, signature: Data) {
        try await tap("Hold your security key to the top of your iPhone.") { s in
            let p = CTAP2.GetAssertion.Parameters(rpId: r.rpId, clientDataHash: r.clientDataHash, allowList: r.credentialIds.map { .init(id: $0) })
            let token = try await token(s, pin: pin, permission: .getAssertion, rpId: r.rpId)
            let a = try await s.getAssertion(parameters: p, token: token).value
            // A key may leave the credential out when there was only one to choose from.
            guard let id = a.credential?.id ?? (r.credentialIds.count == 1 ? r.credentialIds[0] : nil) else {
                throw PlaintextError.Invalid(message: "The key didn't say which of its logins answered. Try again.")
            }
            return (id, a.authenticatorData.rawData, a.signature)
        }
    }

    /// The key wants its PIN for this (alwaysUv when signing in).
    static func wantsPin(_ e: Error) -> Bool {
        if case CTAP2.SessionError.ctapError(.puatRequired, _) = e { return true }
        return false
    }

    private static func token(_ s: CTAP2.Session, pin: String?, permission: CTAP2.ClientPin.Permission, rpId: String) async throws -> CTAP2.Token? {
        guard let pin, !pin.isEmpty else { return nil }
        return try await s.getPinUVToken(using: .pin(pin), permissions: permission, rpId: rpId)
    }

    /// One NFC session: the system's sheet asks for the tap, and closes with a tick once `work` is done.
    private static func tap<T>(_ message: String, _ work: (CTAP2.Session) async throws -> T) async throws -> T {
        let c = try await NFCSmartCardConnection(alertMessage: message)
        do {
            let r = try await work(try await CTAP2.Session.makeSession(connection: c))
            await c.close(message: "Done")
            return r
        } catch {
            // The sheet shows the error's description: in the same words as the app.
            await c.close(error: Say(errorDescription: text(error) ?? errorText(error)))
            throw error
        }
    }

    private struct Say: LocalizedError {
        let errorDescription: String?
    }

    /// The person closed the NFC sheet.
    static func cancelled(_ e: Error) -> Bool {
        switch e {
        case SmartCardConnectionError.cancelledByUser, CTAP2.SessionError.connectionError(.cancelledByUser, _): return true
        default: return false
        }
    }

    /// What went wrong, in the words the other apps use (ffi/src/usb_key.rs).
    static func text(_ e: Error) -> String? {
        let code: CTAP2.Error
        switch e {
        case CTAP2.SessionError.ctapError(let c, _): code = c
        case SmartCardConnectionError.cancelledByUser, CTAP2.SessionError.connectionError(.cancelledByUser, _): return "Cancelled. Try again when your key is at hand."
        case SmartCardConnectionError.connectionLost, CTAP2.SessionError.connectionError(.connectionLost, _):
            return "The key moved away before it answered. Hold it still against the top of your iPhone until the tick."
        case is SmartCardConnectionError, is CTAP2.SessionError: return "The security key didn't answer over NFC. Try again."
        default: return nil
        }
        switch code {
        case .pinInvalid: return "Wrong security key PIN."
        case .puatRequired: return "This security key wants its PIN: type it above."
        case .pinNotSet: return "This security key has no PIN. Leave the PIN empty, or set one first."
        case .pinAuthInvalid: return "The security key refused the PIN check. Try again."
        case .pinAuthBlocked: return "Too many wrong PINs in a row. Take the key away, then try again."
        case .pinBlocked: return "The security key's PIN is blocked for good. Only a reset, which erases the key, unblocks it."
        case .credentialExcluded: return "That security key is already one this account signs in with."
        case .noCredentials: return "This key isn't one this account signs in with. Try another key."
        case .uvBlocked: return "The security key's fingerprint reader is blocked after too many tries. Its PIN still works."
        case .uvInvalid: return "The security key didn't recognise the fingerprint. Try again."
        case .operationDenied: return "The security key declined."
        case .keepaliveCancel: return "Cancelled at the security key."
        default: return "The security key refused. Try again."
        }
    }
}
#endif
