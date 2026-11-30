import Darwin
import Foundation
import Security

struct SystemControlCredentialStore {
    private let directory: URL
    private let fileManager = FileManager.default
    var tokenURL: URL { directory.appendingPathComponent("token") }

    init(applicationDirectory: URL) {
        directory = applicationDirectory.appendingPathComponent("ComputerControl", isDirectory: true)
    }

    func loadOrCreate() throws -> String {
        try prepareDirectory()
        if fileManager.fileExists(atPath: tokenURL.path) { return try readToken() }
        return try writeToken(replacing: false)
    }

    func replace() throws {
        try prepareDirectory()
        _ = try writeToken(replacing: true)
    }

    private func prepareDirectory() throws {
        try fileManager.createDirectory(at: directory, withIntermediateDirectories: true,
                                        attributes: [.posixPermissions: 0o700])
        let attributes = try fileManager.attributesOfItem(atPath: directory.path)
        guard attributes[.type] as? FileAttributeType == .typeDirectory,
              (attributes[.ownerAccountID] as? NSNumber)?.uint32Value == geteuid() else {
            throw SystemControlError("电脑控制的凭据目录不是当前用户的目录。")
        }
        try fileManager.setAttributes([.posixPermissions: 0o700], ofItemAtPath: directory.path)
    }

    private func readToken() throws -> String {
        let attributes = try fileManager.attributesOfItem(atPath: tokenURL.path)
        guard attributes[.type] as? FileAttributeType == .typeRegular,
              (attributes[.ownerAccountID] as? NSNumber)?.uint32Value == geteuid(),
              (attributes[.posixPermissions] as? NSNumber)?.intValue == 0o600,
              (attributes[.size] as? NSNumber)?.intValue == 44,
              let token = try? String(contentsOf: tokenURL, encoding: .utf8),
              Data(base64Encoded: token)?.count == 32 else {
            throw SystemControlError("无法读取电脑控制授权。请点击「刷新授权」，然后重新复制 MCP 配置。")
        }
        return token
    }

    private func writeToken(replacing: Bool) throws -> String {
        var random = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, random.count, &random) == errSecSuccess else {
            throw SystemControlError("无法生成电脑控制令牌。")
        }
        let token = Data(random).base64EncodedString()
        let staging = directory.appendingPathComponent(UUID().uuidString)
        defer { try? fileManager.removeItem(at: staging) }
        guard fileManager.createFile(atPath: staging.path, contents: Data(token.utf8),
                                     attributes: [.posixPermissions: 0o600]) else {
            throw SystemControlError("无法保存电脑控制授权。")
        }
        // A first enable only publishes a new credential when the destination is still absent.
        let result = replacing ? rename(staging.path, tokenURL.path) : link(staging.path, tokenURL.path)
        if result == 0 { return token }
        if !replacing && errno == EEXIST { return try readToken() }
        throw SystemControlError("无法保存电脑控制授权。")
    }
}
