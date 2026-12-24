// What the app does: installs the chosen game's voices (downloaded from Hugging Face, checked against
// their SHA-256), espeak-ng's data, registers the voices' extension with macOS and checks that the
// voices speak; or takes it all out again. As the Windows setup does (DOCS.md, "The installer").

import AVFoundation
import CryptoKit
import Foundation

enum Game: String, CaseIterable {
    case retail, forever, all

    var title: String {
        switch self {
        case .retail: return "World of Warcraft (retail)"
        case .forever: return "WoW Forever"
        case .all: return "Both"
        }
    }

    /// WoW Forever's races with the raid voices, and retail's: every race but Forever's own (its
    /// Skyborne), as tools/Build-Installer.ps1 chooses them.
    static let foreverGroups: Set<String> = ["human", "dwarf", "nightelf", "gnome", "skyborne", "orc", "undead",
                                             "tauren", "troll", "leaders", "murloc"]
    static let foreverOnly: Set<String> = ["skyborne"]

    func includes(model: String) -> Bool {
        let group = model.split(separator: "_").first.map(String.init) ?? model
        switch self {
        case .retail: return !Game.foreverOnly.contains(group)
        case .forever: return Game.foreverGroups.contains(group)
        case .all: return true
        }
    }
}

/// A published model: its folder's name and its model.onnx's SHA-256 and size (voices-info).
struct Model {
    let name: String
    let sha256: String
    let size: Int64
}

enum Failure: LocalizedError {
    case message(String)
    var errorDescription: String? { if case .message(let text) = self { return text }; return nil }
}

final class Installer: @unchecked Sendable {
    static let appID = "ee.sahnet.spokenplayers.voicepack"
    static let extensionID = appID + ".voices"
    static let source = "https://huggingface.co/sahnetee/spoken-players"

    let fileManager = FileManager.default
    let bundle = Bundle.main
    /// What to say as it goes: a line of text, and how far along it is (0 to 1, nil: no measure).
    let report: (String, Double?) -> Void

    init(report: @escaping (String, Double?) -> Void) {
        self.report = report
    }

    // ---- Places ----

    static let root: URL = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Application Support/Spoken Players Voicepack", isDirectory: true)
    var voicesDir: URL { Installer.root.appendingPathComponent("voices", isDirectory: true) }
    var dataDir: URL { Installer.root.appendingPathComponent("espeak-ng-data", isDirectory: true) }
    var gameFile: URL { Installer.root.appendingPathComponent("game.txt") }
    var resources: URL { bundle.resourceURL! }
    var appURL: URL { bundle.bundleURL }
    var extensionURL: URL { appURL.appendingPathComponent("Contents/PlugIns/SpokenVoices.appex") }

    /// The Hugging Face commit the app was built for (the models are downloaded from it).
    var revision: String {
        (try? String(contentsOf: resources.appendingPathComponent("revision.txt"), encoding: .utf8))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? "main"
    }

    /// The game chosen last time.
    var lastGame: Game? {
        (try? String(contentsOf: gameFile, encoding: .utf8)).flatMap {
            Game(rawValue: $0.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    /// The models the app can install (voices-info in its resources).
    func published() throws -> [Model] {
        let info = resources.appendingPathComponent("voices-info", isDirectory: true)
        let names = try fileManager.contentsOfDirectory(atPath: info.path).filter { !$0.hasPrefix(".") }.sorted()
        return try names.map { name in
            let text = try String(contentsOf: info.appendingPathComponent("\(name)/model.onnx.sha256"), encoding: .utf8)
            let fields = text.split(whereSeparator: \.isWhitespace)
            guard fields.count >= 2, fields[0].count == 64, let size = Int64(fields[1]) else {
                throw Failure.message("voices-info/\(name)/model.onnx.sha256 is not '<sha256> <size>'")
            }
            return Model(name: name, sha256: fields[0].lowercased(), size: size)
        }
    }

    /// The models installed (folders in voices with a model.onnx).
    func installedModels() -> [String] {
        ((try? fileManager.contentsOfDirectory(atPath: voicesDir.path)) ?? [])
            .filter { fileManager.fileExists(atPath: voicesDir.appendingPathComponent("\($0)/model.onnx").path) }
            .sorted()
    }

    func url(of model: Model) -> URL {
        URL(string: "\(Installer.source)/resolve/\(revision)/\(model.name)/model.onnx")!
    }

    /// Whether the app runs from where it will stay: macOS runs a downloaded app from a random
    /// read-only place until it is moved (App Translocation), and the voices' extension must be
    /// registered where the app stays.
    var isTranslocated: Bool { appURL.path.contains("/AppTranslocation/") }

    // ---- Installing ----

    func install(game: Game) async throws {
        if isTranslocated {
            throw Failure.message("Move \"\(appURL.lastPathComponent)\" to your Applications folder first, then open it from there.")
        }
        let all = try published()
        let chosen = all.filter { game.includes(model: $0.name) }
        try fileManager.createDirectory(at: voicesDir, withIntermediateDirectories: true)

        report("Installing espeak-ng's data ...", nil)
        try installData()

        // Models of races left out, and the folders of models no longer published, go.
        let keep = Set(chosen.map(\.name))
        for name in (try? fileManager.contentsOfDirectory(atPath: voicesDir.path)) ?? [] where !keep.contains(name) {
            try? fileManager.removeItem(at: voicesDir.appendingPathComponent(name))
        }
        // The game the voices folder is now for, even if a download fails below.
        try game.rawValue.write(to: gameFile, atomically: true, encoding: .utf8)

        let missing = chosen.filter { !isCurrent($0) }
        let total = missing.reduce(Int64(0)) { $0 + $1.size }
        var done: Int64 = 0
        for (index, model) in missing.enumerated() {
            try await download(model, number: index + 1, of: missing.count) { written in
                let fraction = total > 0 ? Double(done + written) / Double(total) : nil
                return fraction
            }
            done += model.size
        }
        // The small files, also of models already there (they may have changed).
        for model in chosen {
            try installSmallFiles(of: model)
        }
        report("\(chosen.count) voices installed (\(missing.count) downloaded).", 1)

        try register()
    }

    /// Whether a model is installed as published (its SHA-256 kept beside it, as the Windows setup
    /// keeps it, so nothing has to be hashed again).
    func isCurrent(_ model: Model) -> Bool {
        let dir = voicesDir.appendingPathComponent(model.name)
        guard fileManager.fileExists(atPath: dir.appendingPathComponent("model.onnx").path),
              let kept = try? String(contentsOf: dir.appendingPathComponent("model.onnx.sha256"), encoding: .utf8)
        else { return false }
        return kept.split(whereSeparator: \.isWhitespace).first.map { $0.lowercased() } == model.sha256
    }

    private func installData() throws {
        let source = resources.appendingPathComponent("espeak-ng-data", isDirectory: true)
        let fresh = Installer.root.appendingPathComponent(".espeak-ng-data.new", isDirectory: true)
        let old = Installer.root.appendingPathComponent(".espeak-ng-data.old", isDirectory: true)
        try? fileManager.removeItem(at: fresh)
        try? fileManager.removeItem(at: old)
        try fileManager.copyItem(at: source, to: fresh)
        if fileManager.fileExists(atPath: dataDir.path) {
            try fileManager.moveItem(at: dataDir, to: old)
        }
        try fileManager.moveItem(at: fresh, to: dataDir)
        try? fileManager.removeItem(at: old)
    }

    private func installSmallFiles(of model: Model) throws {
        let info = resources.appendingPathComponent("voices-info/\(model.name)", isDirectory: true)
        let dir = voicesDir.appendingPathComponent(model.name, isDirectory: true)
        try fileManager.createDirectory(at: dir, withIntermediateDirectories: true)
        for file in ["tokens.txt", "voice.json"] {
            let target = dir.appendingPathComponent(file)
            try? fileManager.removeItem(at: target)
            try fileManager.copyItem(at: info.appendingPathComponent(file), to: target)
        }
    }

    /// Downloads a model, checks it against its SHA-256 and puts it in place: the voices' extension
    /// lists a model only once its model.onnx is there, so a half-downloaded one never shows.
    private func download(_ model: Model, number: Int, of count: Int, fraction: @escaping (Int64) -> Double?) async throws {
        let url = url(of: model)
        let megabytes = Double(model.size) / 1_048_576
        var lastError: Error?
        for attempt in 1...3 {
            report(String(format: "Downloading voice %d of %d, %@ (%.0f MB)%@:\n%@", number, count, model.name, megabytes,
                          attempt > 1 ? ", again" : "", url.absoluteString), fraction(0))
            do {
                let file = try await Downloader.file(url) { [report] written, _ in
                    report(String(format: "Downloading voice %d of %d, %@ (%.0f of %.0f MB):\n%@", number, count, model.name,
                                  Double(written) / 1_048_576, megabytes, url.absoluteString), fraction(written))
                }
                defer { try? fileManager.removeItem(at: file) }
                report("Checking \(model.name) ...", fraction(model.size))
                let hash = try sha256(of: file)
                guard hash == model.sha256 else {
                    throw Failure.message("\(model.name) from \(url.absoluteString) is not the one published (SHA-256 \(hash), not \(model.sha256)).")
                }
                let dir = voicesDir.appendingPathComponent(model.name, isDirectory: true)
                try fileManager.createDirectory(at: dir, withIntermediateDirectories: true)
                let target = dir.appendingPathComponent("model.onnx")
                let kept = dir.appendingPathComponent("model.onnx.sha256")
                try? fileManager.removeItem(at: kept)
                try? fileManager.removeItem(at: target)
                try installSmallFiles(of: model)
                try fileManager.moveItem(at: file, to: target)
                try "\(model.sha256) \(model.size)".write(to: kept, atomically: true, encoding: .utf8)
                return
            } catch let failure as Failure {
                throw failure
            } catch let status as HTTPStatus where !status.isTransient {
                throw Failure.message("Could not download \(model.name) from \(url.absoluteString): \(status.localizedDescription)")
            } catch {
                lastError = error
                if attempt < 3 { try await Task.sleep(nanoseconds: UInt64(attempt) * 2_000_000_000) }
            }
        }
        throw Failure.message("Could not download \(model.name) from \(url.absoluteString): \(lastError?.localizedDescription ?? "?")")
    }

    private func sha256(of file: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        var hasher = SHA256()
        while let chunk = try handle.read(upToCount: 4 << 20), !chunk.isEmpty {
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    // ---- Registering ----

    static let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"

    @discardableResult
    private func run(_ tool: String, _ arguments: [String]) -> Int32 {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return -1 }
        process.waitUntilExit()
        return process.terminationStatus
    }

    /// Tells macOS about the voices' extension (where the app is now) and to list the voices again.
    func register() throws {
        report("Registering the voices with macOS ...", nil)
        run(Installer.lsregister, ["-f", appURL.path])
        run("/usr/bin/pluginkit", ["-a", extensionURL.path])
        run("/usr/bin/pluginkit", ["-e", "use", "-i", Installer.extensionID])
        AVSpeechSynthesisProviderVoice.updateSpeechVoices()
    }

    // ---- Checking ----

    /// The voices macOS lists from this voicepack.
    func listedVoices() -> [AVSpeechSynthesisVoice] {
        AVSpeechSynthesisVoice.speechVoices().filter { $0.identifier.hasPrefix(Installer.extensionID + ".") }
    }

    /// Checks that macOS lists the installed voices and that one speaks: says a line into memory, never
    /// played, as WoW would say it. Returns what it found.
    func test() async throws -> String {
        let installed = installedModels()
        guard let first = installed.first(where: { $0.hasSuffix("_male") || $0.hasSuffix("_female") }) ?? installed.first else {
            throw Failure.message("No voices are installed.")
        }
        report("Waiting for macOS to list the voices ...", nil)
        AVSpeechSynthesisProviderVoice.updateSpeechVoices()
        var listed: [AVSpeechSynthesisVoice] = []
        for _ in 0..<60 {
            listed = listedVoices()
            if listed.count >= installed.count { break }
            try await Task.sleep(nanoseconds: 500_000_000)
        }
        guard let voice = listed.first(where: { $0.identifier.hasSuffix("." + first) }) else {
            throw Failure.message("macOS lists \(listed.count) of the \(installed.count) voices installed, not \(first). "
                + "Open the app again in a minute; if it still says so, restart the Mac.")
        }
        report("Saying a line with \(voice.name), silently ...", nil)
        // `sptest`: a check, which the engine neither counts as a line heard nor loads ahead for.
        let peak = try await Speaker.peak(of: "{sp:1}<bookmark mark=\"sptest\"/><pitch middle=\"2\">Lok'tar! Well met, friend.</pitch>", voice: voice)
        guard peak > 0.01 else {
            throw Failure.message("\(voice.name) said nothing. For a log, make an empty file named verbose in ~/Library/Containers/\(Installer.extensionID)/Data/Library/Logs/SpokenVoice, check again (--test) and see engine.log beside it.")
        }
        return "macOS lists \(listed.count) Spoken Players voices, and \(voice.name) speaks."
    }

    // ---- Uninstalling ----

    func uninstall() throws {
        report("Removing the voices ...", nil)
        run("/usr/bin/pluginkit", ["-r", extensionURL.path])
        if fileManager.fileExists(atPath: Installer.root.path) {
            try fileManager.removeItem(at: Installer.root)
        }
        AVSpeechSynthesisProviderVoice.updateSpeechVoices()
        report("The voices are removed. Drag \"\(appURL.lastPathComponent)\" to the Trash to remove the app too.", 1)
    }
}

/// A download answered with an HTTP error.
struct HTTPStatus: LocalizedError {
    let code: Int
    var errorDescription: String? { "HTTP \(code)" }
    /// Worth trying again: the server busy or failing for a moment.
    var isTransient: Bool { code == 408 || code == 429 || code >= 500 }
}

/// One file downloaded, reporting how much of it has come.
final class Downloader: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    private var continuation: CheckedContinuation<URL, Error>?
    private let progress: (Int64, Int64) -> Void
    private var lastReport = Date.distantPast

    private init(progress: @escaping (Int64, Int64) -> Void) {
        self.progress = progress
    }

    static func file(_ url: URL, progress: @escaping (Int64, Int64) -> Void) async throws -> URL {
        let downloader = Downloader(progress: progress)
        let session = URLSession(configuration: .default, delegate: downloader, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        return try await withCheckedThrowingContinuation { continuation in
            downloader.continuation = continuation
            session.downloadTask(with: url).resume()
        }
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData bytesWritten: Int64,
                    totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64) {
        if Date().timeIntervalSince(lastReport) > 0.2 {
            lastReport = Date()
            progress(totalBytesWritten, totalBytesExpectedToWrite)
        }
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        if let response = downloadTask.response as? HTTPURLResponse, !(200..<300).contains(response.statusCode) {
            finish(.failure(HTTPStatus(code: response.statusCode)))
            return
        }
        // The file is gone once this returns: moved somewhere of our own first.
        let kept = FileManager.default.temporaryDirectory.appendingPathComponent("spoken-\(UUID().uuidString).onnx")
        do {
            try FileManager.default.moveItem(at: location, to: kept)
            finish(.success(kept))
        } catch {
            finish(.failure(error))
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let error { finish(.failure(error)) }
    }

    private func finish(_ result: Result<URL, Error>) {
        guard let continuation else { return }
        self.continuation = nil
        continuation.resume(with: result)
    }
}

/// Says a line into memory with AVSpeechSynthesizer, as an app would, and measures it.
final class Speaker: NSObject, AVSpeechSynthesizerDelegate, @unchecked Sendable {
    // macOS 27 ends a line with didFinish only, without the empty buffer earlier versions send.
    private var finished: (() -> Void)?
    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { self.finished?() }
    }

    static func peak(of text: String, voice: AVSpeechSynthesisVoice) async throws -> Float {
        let synthesizer = AVSpeechSynthesizer()
        let watcher = Speaker()
        synthesizer.delegate = watcher
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = voice
        return try await withCheckedThrowingContinuation { continuation in
            var peak: Float = 0
            var frames = 0
            var done = false
            let lock = NSLock()
            let finish: (Result<Float, Error>) -> Void = { result in
                lock.lock()
                defer { lock.unlock() }
                guard !done else { return }
                done = true
                continuation.resume(with: result)
            }
            watcher.finished = {
                _ = watcher  // kept alive until the line is done (the delegate is weak)
                finish(frames > 0 ? .success(peak) : .failure(Failure.message("\(voice.name) gave no audio.")))
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + 60) {
                finish(.failure(Failure.message("\(voice.name) did not finish a line within a minute.")))
            }
            synthesizer.write(utterance) { buffer in
                guard let pcm = buffer as? AVAudioPCMBuffer else { return }
                if pcm.frameLength == 0 {
                    _ = synthesizer  // kept alive until the line is done
                    finish(frames > 0 ? .success(peak) : .failure(Failure.message("\(voice.name) gave no audio.")))
                    return
                }
                frames += Int(pcm.frameLength)
                if let samples = pcm.floatChannelData?[0] {
                    for i in 0..<Int(pcm.frameLength) { peak = max(peak, abs(samples[i])) }
                } else if let samples = pcm.int16ChannelData?[0] {
                    for i in 0..<Int(pcm.frameLength) { peak = max(peak, abs(Float(samples[i]) / 32768)) }
                }
            }
        }
    }
}
