#if os(macOS)
import Darwin
import XCTest
@testable import Plaintext

/// The Mac app's side of "Unlocking through the desktop app": the pairing code and checks, the framing, and the
/// socket itself, talked to as plaintext-native-host and the CLI do.
@MainActor
final class BridgeTests: XCTestCase {
    /// Answers prompts without a person.
    struct Answering: BridgePrompts {
        var pairs = true
        var allows = true
        /// The codes the pairing prompts showed.
        @MainActor static var codes: [String] = []
        func pair(name: String, code: String, valid: @escaping () -> Bool) async -> Bool {
            Answering.codes.append(code)
            return pairs
        }
        func allow(reason: String, front: Bool, valid: @escaping () -> Bool) async -> Bool { allows }
        /// What the person does with a locked app: nothing here, so a question ends as soon as they're seen to have left.
        var unlocks: @MainActor (AppModel) async -> Void = { m in
            m.unlocking = true
            try? await Task.sleep(for: .milliseconds(200))
            m.unlocking = false
        }
        func unlock(_ model: AppModel) async { await unlocks(model) }
        var inFront = false
    }

    /// The browser's Unlock on a locked app asks the person at once, and Cancel ends it in seconds, not after the two
    /// minutes a question may wait: the browser's button spun all that time (#1940).
    func testUnlockAsksAndCancels() async throws {
        let bridge = Bridge.shared
        try XCTSkipIf(bridge.appUnlocked, "the test app has nobody signed in")
        let oldPrompts = bridge.prompts
        defer { bridge.prompts = oldPrompts }
        var asked = 0
        var prompts = Answering()
        let cancel = prompts.unlocks
        prompts.unlocks = { m in asked += 1; await cancel(m) }
        bridge.prompts = prompts
        let start = Date()
        do {
            _ = try await bridge.waitUnlocked()
            XCTFail("it isn't unlocked")
        } catch let f as Bridge.Fail {
            XCTAssertEqual(f.name, "locked")
        }
        XCTAssertEqual(asked, 1)
        XCTAssertLessThan(Date().timeIntervalSince(start), 20)
        // Still in the app (typing the password, say): it goes on waiting.
        prompts.inFront = true
        bridge.prompts = prompts
        var ended = false
        let wait = Task { _ = try? await bridge.waitUnlocked(); ended = true }
        try await Task.sleep(for: .seconds(Bridge.leaves + 1.5))
        XCTAssertFalse(ended)
        prompts.inFront = false
        bridge.prompts = prompts
        await wait.value
    }

    func testSSHAgentAsks() {
        let ask = { (program: String, user: String?, namespace: String?, forwarded: Bool) in
            SSHAgent.reason(SshAsk(program: program, key: "GitHub", user: user, namespace: namespace, forwarded: forwarded))
        }
        XCTAssertEqual(ask("ssh", "git", nil, false), "let ssh sign in as git with your SSH key “GitHub”")
        XCTAssertEqual(ask("ssh-keygen", nil, "git", false), "let ssh-keygen sign a Git commit or tag with your SSH key “GitHub”")
        XCTAssertEqual(ask("", nil, "file", false), "let a program on this computer use your SSH key “GitHub”")
        // What a server asks for says so, whatever else it is.
        XCTAssertEqual(ask("ssh", "root", nil, true), "let a server you're connected to, through agent forwarding, sign in as root with your SSH key “GitHub”")
        XCTAssertEqual(ask("ssh", nil, "git", true), "let a server you're connected to, through agent forwarding, use your SSH key “GitHub”")
    }

    func testPairingCode() {
        // The same code the CLI, the extension, the Linux and the Windows apps show for it (linux/src/native.rs).
        XCTAssertEqual(Bridge.code("ab", nonce: "cd"), "9560 4847")
        let (id, secret) = (String(repeating: "a", count: 32), String(repeating: "b", count: 64))
        let list = [PairedClient(id: id, name: "Chrome", hash: Bridge.hash(secret), added: 0, cli: false)]
        XCTAssertFalse(list[0].hash.contains(secret), "the secret itself isn't kept")
        XCTAssertEqual(Bridge.find(list, id: id, secret: secret)?.name, "Chrome")
        XCTAssertNil(Bridge.find(list, id: id, secret: String(repeating: "c", count: 64)), "a wrong secret gets nothing")
        XCTAssertNil(Bridge.find(list, id: String(repeating: "1", count: 32), secret: secret), "nor another id")
        XCTAssertNil(Bridge.find(list, id: id, secret: "b"), "nor a malformed secret")
        XCTAssertEqual(Bridge.cleanName("Chrome\n", cli: false), "Chrome")
        XCTAssertEqual(Bridge.cleanName("Chrome", cli: true), "Plaintext CLI", "a CLI pairing can't name itself after a browser")
        XCTAssertEqual(Bridge.cleanName(" \u{7} ", cli: false), "A program on this computer")
        XCTAssertEqual(Bridge.cleanName(String(repeating: "é", count: 50), cli: false), String(repeating: "é", count: 40))
    }

    func testFrames() throws {
        let f = Bridge.frame(["ok": true])
        XCTAssertEqual(Int(f.prefix(4).withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }), f.count - 4)
        XCTAssertEqual(String(decoding: f.dropFirst(4), as: UTF8.self), #"{"ok":true}"#)
        // Too big for one message: an error the popup can show instead.
        let big = Bridge.frame(["ok": String(repeating: "x", count: Bridge.maxReply)])
        XCTAssertLessThan(big.count, Bridge.maxReply)
        let e = try XCTUnwrap(JSONSerialization.jsonObject(with: big.dropFirst(4)) as? [String: Any])
        XCTAssertEqual((e["error"] as? [String: Any])?["name"] as? String, "refused")
    }

    func testManifests() throws {
        let root = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let support = root.appendingPathComponent("Library/Application Support")
        for b in ["Google/Chrome", "BraveSoftware/Brave-Browser"] {
            try FileManager.default.createDirectory(at: support.appendingPathComponent(b), withIntermediateDirectories: true)
        }
        let written = Manifests.write(support: support, host: "/Applications/Plaintext.app/Contents/MacOS/plaintext-native-host").map(\.path)
        // Only Chromium browsers that have run here; Firefox's always (the sandbox can't see its folder).
        XCTAssertEqual(Set(written.map { $0.replacingOccurrences(of: support.path + "/", with: "") }), [
            "Google/Chrome/NativeMessagingHosts/com.borodutch.plaintext.json",
            "BraveSoftware/Brave-Browser/NativeMessagingHosts/com.borodutch.plaintext.json",
            "Mozilla/NativeMessagingHosts/com.borodutch.plaintext.json",
        ])
        XCTAssertFalse(FileManager.default.fileExists(atPath: support.appendingPathComponent("Microsoft Edge").path), "no folder for a browser that isn't here")
        let chrome = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: written[0]))) as? [String: Any])
        XCTAssertEqual(chrome["name"] as? String, "com.borodutch.plaintext")
        XCTAssertEqual(chrome["type"] as? String, "stdio")
        XCTAssertEqual(chrome["allowed_origins"] as? [String], ["chrome-extension://oiedliedmgidafknmdphlncdppjdiapb/", "chrome-extension://gnnkojaoiihmpgkdnoakmeoiolfecnho/", "chrome-extension://iifgpbmpdfbmkfomjldgpdnhejollefe/", "chrome-extension://hkhblccfbkjfhlmcdpkcdabggjnejhfd/"])
        let firefox = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: support.appendingPathComponent("Mozilla/NativeMessagingHosts/com.borodutch.plaintext.json"))) as? [String: Any])
        XCTAssertEqual(firefox["allowed_extensions"] as? [String], ["plaintext@getplaintext.org"])
        XCTAssertEqual(firefox["path"] as? String, "/Applications/Plaintext.app/Contents/MacOS/plaintext-native-host")
    }

    /// The socket, as the host and the CLI use it: pairing, the browser/CLI split, nothing for the unpaired, and the
    /// limits.
    func testSocket() async throws {
        let bridge = Bridge.shared
        let oldPrompts = bridge.prompts
        defer { bridge.prompts = oldPrompts }
        bridge.prompts = Answering()
        let path = NSTemporaryDirectory() + "pt-\(UUID().uuidString.prefix(8)).sock"
        let listener = try XCTUnwrap(BridgeListener.open(path: path) { await Bridge.shared.reply(to: $0) })
        defer { listener.close() }
        var st = stat()
        XCTAssertEqual(stat(path, &st), 0)
        XCTAssertEqual(st.st_mode & 0o777, 0o600, "only this user")
        // A second app leaves it to the first.
        XCTAssertNil(BridgeListener.open(path: path) { _ in Data() })

        let browser = (id: hex(16), secret: hex(32))
        let cli = (id: hex(16), secret: hex(32))
        defer { bridge.remove(browser.id); bridge.remove(cli.id) }
        let c = try Client(path)
        var r = try await c.ask(["action": "status", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(errorName(r), "unpaired", "nothing, not even the accounts, before pairing")
        r = try await c.ask(["action": "pairStart", "name": "Chrome", "kind": "browser", "client": ["id": "nope", "secret": browser.secret]])
        XCTAssertEqual(errorName(r), "refused", "a malformed pairing")
        r = try await c.ask(["action": "pair", "name": "Chrome", "kind": "browser", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(errorName(r), "refused", "nor the pairing before the app's nonce, whose code another program could match")
        r = try await c.ask(["action": "pairStart", "name": "Chrome", "kind": "browser", "client": ["id": browser.id, "secret": browser.secret]])
        let nonce = try XCTUnwrap((r["ok"] as? [String: Any])?["nonce"] as? String)
        XCTAssertTrue(Bridge.hex(nonce, bytes: 16))
        r = try await c.ask(["action": "pairWait", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(r["ok"] as? Bool, true)
        XCTAssertEqual(Answering.codes.last, Bridge.code(browser.secret, nonce: nonce), "the prompt shows the code made with the app's nonce")
        r = try await c.ask(["action": "status", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual((r["ok"] as? [String: Any])?["native"] as? Bool, true)
        XCTAssertEqual((r["ok"] as? [String: Any])?["words"] as? Bool, true, "it tells the popup it makes passphrases")
        r = try await c.ask(["action": "status", "client": ["id": browser.id, "secret": hex(32)]])
        XCTAssertEqual(errorName(r), "unpaired", "a wrong secret")
        r = try await c.ask(["action": "list", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(errorName(r), "locked", "not unlocked for it")
        r = try await c.ask(["action": "session", "server": "https://x", "username": "a", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertNil(r["ok"], "a browser never gets a session")
        r = try await c.ask(["action": "generate", "recipe": ["length": 30], "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(((r["ok"] as? [String: Any])?["password"] as? String)?.count, 30)
        r = try await c.ask(["action": "generate", "recipe": ["type": "memorable", "words": 5, "separator": ".", "capitalize": true], "client": ["id": browser.id, "secret": browser.secret]])
        let words = (((r["ok"] as? [String: Any])?["password"] as? String) ?? "").split(separator: ".")
        XCTAssertEqual(words.count, 5, "passphrases for the popup's generator")
        XCTAssertTrue(words.allSatisfy { $0.first?.isUppercase == true })
        r = try await c.ask(["action": "generate", "recipe": ["type": "memorable", "words": 50, "separator": "<b>"], "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual((((r["ok"] as? [String: Any])?["password"] as? String) ?? "").split(separator: "-").count, 10, "within the app's own word counts and separators")
        r = try await c.ask(["action": "generate", "recipe": ["type": "username"], "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertNotNil((((r["ok"] as? [String: Any])?["password"] as? String) ?? "").range(of: "^[a-z]{6,18}[0-9]{2}$", options: .regularExpression), "a username")
        for action in ["generated", "ownNames"] {
            r = try await c.ask(["action": action, "value": "x", "client": ["id": browser.id, "secret": browser.secret]])
            XCTAssertEqual(errorName(r), "locked", "nor the generator's history while the app is locked")
        }
        r = try await c.ask(["action": "addLogin", "key": "a", "vault": "b", "title": "x", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(errorName(r), "locked", "nor adds a login while the app is locked")

        // The CLI's pairing shows as the CLI, never reads items, and asks only for an account the app has.
        let other = Bridge.shared.prompts
        bridge.prompts = Answering(pairs: false)
        r = try await pair(c, kind: "cli", cli)
        XCTAssertEqual(errorName(r), "refused", "declined")
        bridge.prompts = other
        r = try await pair(c, kind: "cli", cli)
        XCTAssertEqual(r["ok"] as? Bool, true)
        XCTAssertEqual(bridge.paired.first { $0.id == cli.id }?.name, "Plaintext CLI")
        r = try await c.ask(["action": "item", "key": "a", "vault": "b", "id": "c", "client": ["id": cli.id, "secret": cli.secret]])
        XCTAssertEqual(errorName(r), "refused")
        r = try await c.ask(["action": "session", "server": "https://vault.example.com", "username": "nobody", "client": ["id": cli.id, "secret": cli.secret]])
        XCTAssertEqual(errorName(r), "not_found")

        // Unpaired by itself: gone.
        r = try await c.ask(["action": "unpair", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(r["ok"] as? Bool, true)
        r = try await c.ask(["action": "status", "client": ["id": browser.id, "secret": browser.secret]])
        XCTAssertEqual(errorName(r), "unpaired")

        // More than 64 KB: the connection closes unanswered.
        let big = try Client(path)
        let reply = try await big.raw(Data(count: Bridge.maxAsk + 1))
        XCTAssertNil(reply)
    }

    /// The real plaintext-native-host from Contents/MacOS relays a browser's pairing and questions to the app.
    /// Only unsandboxed (a sandboxed test host's folder is out of the host's sandbox), as apple/TESTING.md runs it.
    func testThroughTheHost() async throws {
        guard ProcessInfo.processInfo.environment["APP_SANDBOX_CONTAINER_ID"] == nil else { throw XCTSkip("the test app is sandboxed") }
        let host = try XCTUnwrap(Bundle.main.url(forAuxiliaryExecutable: "plaintext-native-host"), "run apple/build-rust.sh first")
        let bridge = Bridge.shared
        let oldPrompts = bridge.prompts
        defer { bridge.prompts = oldPrompts }
        bridge.prompts = Answering()
        // Where both host/ versions look: PLAINTEXT_APP_SOCKET, or the runtime folder on older ones. 0700, as host/ checks.
        let dir = "/tmp/pt-\(UUID().uuidString.prefix(6))"
        try FileManager.default.createDirectory(atPath: dir + "/plaintext-desktop", withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(atPath: dir) }
        let path = dir + "/plaintext-desktop/native.sock"
        let listener = try XCTUnwrap(BridgeListener.open(path: path) { await Bridge.shared.reply(to: $0) })
        defer { listener.close() }
        let me = (id: hex(16), secret: hex(32))
        defer { bridge.remove(me.id) }
        let replies = try await Task.detached { () throws -> [[String: Any]] in
            let p = Process()
            p.executableURL = host
            p.environment = ["HOME": NSHomeDirectory(), "PLAINTEXT_APP_SOCKET": path, "XDG_RUNTIME_DIR": dir]
            let (input, output) = (Pipe(), Pipe())
            (p.standardInput, p.standardOutput) = (input, output)
            try p.run()
            var out: [[String: Any]] = []
            for msg: [String: Any] in [
                ["action": "pairStart", "name": "Chrome", "kind": "browser", "client": ["id": me.id, "secret": me.secret]],
                ["action": "pairWait", "client": ["id": me.id, "secret": me.secret]],
                ["action": "status", "client": ["id": me.id, "secret": me.secret]],
                ["action": "totp", "spec": "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", "client": ["id": me.id, "secret": me.secret]],
            ] {
                let body = try JSONSerialization.data(withJSONObject: msg)
                var len = UInt32(body.count)
                input.fileHandleForWriting.write(Data(bytes: &len, count: 4) + body)
                let head = output.fileHandleForReading.readData(ofLength: 4)
                guard head.count == 4 else { break }
                let reply = output.fileHandleForReading.readData(ofLength: Int(head.withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }))
                out.append(try JSONSerialization.jsonObject(with: reply) as? [String: Any] ?? [:])
            }
            try input.fileHandleForWriting.close()
            p.waitUntilExit()
            return out
        }.value
        XCTAssertEqual(replies.count, 4, "\(replies)")
        XCTAssertEqual(replies.dropFirst().first?["ok"] as? Bool, true, "\(replies)")
        XCTAssertEqual((replies.dropFirst(2).first?["ok"] as? [String: Any])?["native"] as? Bool, true)
        XCTAssertEqual(((replies.last?["ok"] as? [Any])?.first as? String)?.count, 6)
    }

    /// Pair as the CLI and the extension do: start, then wait for the person's answer.
    private func pair(_ c: Client, kind: String, _ me: (id: String, secret: String)) async throws -> [String: Any] {
        let client = ["id": me.id, "secret": me.secret]
        let r = try await c.ask(["action": "pairStart", "name": "Chrome", "kind": kind, "client": client])
        guard r["ok"] != nil else { return r }
        return try await c.ask(["action": "pairWait", "client": client])
    }

    private func hex(_ n: Int) -> String { (0..<n).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined() }

    private func errorName(_ r: [String: Any]) -> String? { (r["error"] as? [String: Any])?["name"] as? String }

    /// A connection, as the host makes one.
    final class Client: @unchecked Sendable {
        let fd: Int32
        init(_ path: String) throws {
            fd = socket(AF_UNIX, SOCK_STREAM, 0)
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: Array(path.utf8) + [0]) }
            let r = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
            guard r == 0 else { throw POSIXError(.ECONNREFUSED) }
            var one: Int32 = 1
            setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        }
        deinit { close(fd) }

        func ask(_ msg: [String: Any]) async throws -> [String: Any] {
            let reply = try await raw(try JSONSerialization.data(withJSONObject: msg))
            return try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(reply)) as? [String: Any])
        }

        /// Sends one frame, off the main thread (the app answers there); nil when the app closed the connection.
        func raw(_ body: Data) async throws -> Data? {
            let fd = fd
            return await Task.detached {
                var len = UInt32(body.count)
                let frame = Data(bytes: &len, count: 4) + body
                _ = frame.withUnsafeBytes { write(fd, $0.baseAddress, frame.count) }
                func read(_ n: Int) -> Data? {
                    var buf = [UInt8](repeating: 0, count: n), got = 0
                    while got < n {
                        let r = buf.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress! + got, n - got) }
                        guard r > 0 else { return nil }
                        got += r
                    }
                    return Data(buf)
                }
                guard let head = read(4) else { return nil }
                return read(Int(head.withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }))
            }.value
        }
    }
}
#endif
