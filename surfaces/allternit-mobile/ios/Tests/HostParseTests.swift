import XCTest
@testable import Allternit

/// Shell IA I6: Quick connect parse (the six contract vectors, same as web
/// parse-host.test.ts and Android HostParseTest), the connect answer, the
/// runtime failure words, and the O5 saved-server merge.
@MainActor
final class HostParseTests: XCTestCase {
    // MARK: Parse

    func testHasTheSixContractVectors() {
        XCTAssertEqual(HostParse.vectors.count, 7)
    }

    func testContractVectors() {
        for v in HostParse.vectors {
            XCTAssertEqual(HostParse.parse(v.input), v.expected, v.input)
        }
        XCTAssertEqual(HostParse.parse("example.com"), HostParse.Parsed(user: "root", host: "example.com", port: 22))
        XCTAssertEqual(HostParse.parse("eoj@10.0.0.5"), HostParse.Parsed(user: "eoj", host: "10.0.0.5", port: 22))
        XCTAssertEqual(HostParse.parse("build.local:2222"), HostParse.Parsed(user: "root", host: "build.local", port: 2222))
        XCTAssertEqual(HostParse.parse("deploy@box.example.com:2200"), HostParse.Parsed(user: "deploy", host: "box.example.com", port: 2200))
        XCTAssertEqual(HostParse.parse("ops@[fe80::1]:2222"), HostParse.Parsed(user: "ops", host: "[fe80::1]", port: 2222))
        XCTAssertNil(HostParse.parse("not a host"))
        XCTAssertNil(HostParse.parse("eoj@"))
    }

    func testTrimsAndRejectsBadInput() {
        XCTAssertEqual(HostParse.parse("  eoj@box  "), HostParse.Parsed(user: "eoj", host: "box", port: 22))
        XCTAssertNil(HostParse.parse("a@b:99999"))
        XCTAssertNil(HostParse.parse("a@b:0"))
        XCTAssertNil(HostParse.parse(""))
        XCTAssertNil(HostParse.parse("eoj@"))
    }

    func testHostForAPIDropsIPv6Brackets() {
        XCTAssertEqual(HostParse.hostForAPI("[fe80::1]"), "fe80::1")
        XCTAssertEqual(HostParse.hostForAPI("box.local"), "box.local")
    }

    func testFormatReadsBackThroughParse() {
        XCTAssertEqual(HostParse.format(user: nil, host: "nas.local", port: 22), "nas.local")
        XCTAssertEqual(HostParse.format(user: "admin", host: "nas.local", port: 2222), "admin@nas.local:2222")
        let v6 = HostParse.format(user: "ops", host: "fe80::1", port: 2200)
        XCTAssertEqual(v6, "ops@[fe80::1]:2200")
        XCTAssertEqual(HostParse.parse(v6), HostParse.Parsed(user: "ops", host: "[fe80::1]", port: 2200))
        XCTAssertEqual(HostParse.target(HostParse.parse("box")!), "root@box:22")
    }

    // MARK: Connect answer (a 200 that is not `connected` is never success)

    func testAuthFailedOn200IsNotSuccess() {
        let a = SSHConnectAnswer(json: ["status": "auth_failed", "fingerprint": "SHA256:abc"])
        XCTAssertFalse(a.success)
        XCTAssertEqual(a.status, "auth_failed")
        XCTAssertEqual(a.error, "The server refused the sign-in.")
        XCTAssertEqual(a.fingerprint, "SHA256:abc")
    }

    func testHostKeyChangedCarriesBothFingerprints() {
        let a = SSHConnectAnswer(json: ["status": "host_key_changed", "fingerprint": "SHA256:new",
                                        "expected_fingerprint": "SHA256:old", "message": "Host key changed."])
        XCTAssertFalse(a.success)
        XCTAssertEqual(a.error, "Host key changed.")
        XCTAssertEqual(a.fingerprint, "SHA256:new")
        XCTAssertEqual(a.expectedFingerprint, "SHA256:old")
    }

    func testConnectedIsSuccessUnlessTheServerSaysOtherwise() {
        let ok = SSHConnectAnswer(json: ["status": "connected", "success": true, "key_installed": true])
        XCTAssertTrue(ok.success)
        XCTAssertNil(ok.error)
        XCTAssertTrue(ok.keyInstalled)

        let contradicted = SSHConnectAnswer(json: ["status": "connected", "success": false])
        XCTAssertFalse(contradicted.success)
        XCTAssertEqual(contradicted.status, "error")

        let unknown = SSHConnectAnswer(json: ["status": "weird"])
        XCTAssertFalse(unknown.success)
        XCTAssertEqual(unknown.status, "error")
        XCTAssertEqual(unknown.error, "The server did not connect.")

        XCTAssertFalse(SSHConnectAnswer(json: nil).success)
    }

    // MARK: Runtime failures

    func testGatedAndMissingRoutesTurnTheTileOff() {
        let gated = SSHConnectionsClient.runtimeFailure(status: 404, code: "local_runtime_only", message: "local_runtime_only")
        XCTAssertTrue(gated.turnedOff)
        XCTAssertEqual(gated.message, SSHConnectionsClient.localRuntimeOnlyCopy)

        let older = SSHConnectionsClient.runtimeFailure(status: 404, code: "not_found", message: nil)
        XCTAssertTrue(older.turnedOff)
        XCTAssertEqual(older.message, SSHConnectionsClient.olderRuntimeCopy)

        let signedOut = SSHConnectionsClient.runtimeFailure(status: 401, code: nil, message: nil)
        XCTAssertTrue(signedOut.turnedOff)
        XCTAssertEqual(signedOut.message, SSHConnectionsClient.signInCopy)

        let busy = SSHConnectionsClient.runtimeFailure(status: 503, code: "discovery_unavailable",
                                                        message: "This computer could not scan its local network.")
        XCTAssertFalse(busy.turnedOff)
        XCTAssertEqual(busy.message, "This computer could not scan its local network.")

        let noComputer = SSHConnectionsClient.off(RuntimeRelayError.noComputer)
        XCTAssertTrue(noComputer.turnedOff)
        XCTAssertEqual(noComputer.message, SSHConnectionsClient.noComputerCopy)
    }

    // MARK: O5 saved servers

    func testSavedServerRowKeepsOnlyLiveSSHRows() {
        XCTAssertNotNil(SSHSavedServer(row: ["id": "c1", "kind": "byo_vps", "provider": "ssh", "status": "running", "host": "box"]))
        XCTAssertNil(SSHSavedServer(row: ["id": "c2", "kind": "byo_vps", "provider": "hetzner", "status": "running"]))
        XCTAssertNil(SSHSavedServer(row: ["id": "c3", "kind": "cloud_desktop", "provider": "ssh", "status": "running"]))
        XCTAssertNil(SSHSavedServer(row: ["id": "c4", "kind": "byo_vps", "provider": "ssh", "status": "deleted"]))
    }

    func testMergeAddsSavedServersOnceAndSkipsKnownMachines() throws {
        let a = try XCTUnwrap(SSHSavedServer(row: ["id": "c1", "kind": "byo_vps", "provider": "ssh", "status": "running",
                                                   "host": "box", "native_id": "conn-1"]))
        let dup = try XCTUnwrap(SSHSavedServer(row: ["id": "c2", "kind": "byo_vps", "provider": "ssh", "status": "stopped",
                                                     "native_id": "conn-1"]))
        let known = try XCTUnwrap(SSHSavedServer(row: ["id": "cloud-9", "kind": "byo_vps", "provider": "ssh", "status": "running"]))
        let cloud = ACISavedServers.row(known) // stands in for a cloud row with the same id
        let merged = ACISavedServers.merge(cloud: [cloud], saved: [a, dup, known].map(ACISavedServers.row))
        XCTAssertEqual(merged.map(\.id), ["cloud-9", "c1"])

        let row = ACISavedServers.row(a)
        XCTAssertEqual(row.group, "Your servers")
        XCTAssertEqual(row.provider, "Your server")
        XCTAssertEqual(row.status, "online")
        XCTAssertTrue(row.isOnline)
        XCTAssertEqual(row.address, "box")
        XCTAssertFalse(ACISavedServers.row(dup).isOnline)
    }
}
