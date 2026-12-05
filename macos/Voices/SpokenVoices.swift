// The voicepack's voices for macOS: a speech synthesizer extension (an Audio Unit macOS loads for any
// app that speaks with AVSpeechSynthesizer, WoW among them). Each installed model is one voice,
// "Spoken Players Orc Male", as on Windows; the engine (macos/engine, Rust) does the speaking.

import AVFoundation
import AudioToolbox
import os

let log = Logger(subsystem: "ee.sahnet.spokenplayers.voicepack", category: "voices")

/// Where the voices are: the folder the app installs them in. The extension is sandboxed; its
/// entitlements let it read this folder (Voices.entitlements). NSHomeDirectory() is the sandbox's,
/// so the user's home comes from the user database.
enum Place {
    static let home: String = {
        if let entry = getpwuid(getuid()), let dir = entry.pointee.pw_dir { return String(cString: dir) }
        return NSHomeDirectory()
    }()
    static let root = home + "/Library/Application Support/Spoken Players Voicepack"
    /// The log, in the extension's own container: ~/Library/Containers/<id>/Data/Library/Logs/SpokenVoice.
    static let logs = NSHomeDirectory() + "/Library/Logs/SpokenVoice"
}

enum Engine {
    /// Sets the engine up, once per process.
    static let ready: Void = {
        spv_init(Place.root, Place.logs, ProcessInfo.processInfo.physicalMemory >> 20)
    }()

    struct Voice {
        let model: String
        let name: String
        let female: Bool
    }

    static func voices() -> [Voice] {
        _ = ready
        let size = spv_voices(nil, 0)
        var buffer = [CChar](repeating: 0, count: size + 1)
        _ = spv_voices(&buffer, buffer.count)
        let list = buffer.withUnsafeBufferPointer { String(cString: $0.baseAddress!) }
        return list.split(separator: "\n").compactMap { line in
            let fields = line.split(separator: "\t", omittingEmptySubsequences: false)
            guard fields.count == 3 else { return nil }
            return Voice(model: String(fields[0]), name: String(fields[1]), female: fields[2] == "2")
        }
    }
}

/// A line's audio, between the engine (which makes it a sentence at a time) and the render block
/// (which plays it).
final class Line: @unchecked Sendable {
    private let condition = NSCondition()
    private var samples: [Float] = []
    private var read = 0
    private var finished = false
    private var cancelled = false

    /// The engine's audio; false once the line is cancelled (the engine then stops).
    func push(_ new: UnsafeBufferPointer<Float>) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        if cancelled { return false }
        samples.append(contentsOf: new)
        condition.broadcast()
        return true
    }

    var isCancelled: Bool {
        condition.lock()
        defer { condition.unlock() }
        return cancelled
    }

    func finish() {
        condition.lock()
        finished = true
        condition.broadcast()
        condition.unlock()
    }

    func cancel() {
        condition.lock()
        cancelled = true
        condition.broadcast()
        condition.unlock()
    }

    /// Fills `out` with the next `frames` samples, waiting a while for the engine to make them (so a
    /// line does not start with silence); silence where there are none yet. True once the line is
    /// all played, or cancelled.
    func render(_ out: UnsafeMutablePointer<Float>, _ frames: Int) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date().addingTimeInterval(10)
        while samples.count - read < frames && !finished && !cancelled {
            if !condition.wait(until: deadline) { break }
        }
        let count = cancelled ? 0 : min(frames, samples.count - read)
        if count > 0 {
            samples.withUnsafeBufferPointer { out.update(from: $0.baseAddress! + read, count: count) }
            read += count
        }
        if count < frames { (out + count).update(repeating: 0, count: frames - count) }
        if read > 1 << 16 && read * 2 > samples.count {
            samples.removeFirst(read)
            read = 0
        }
        return cancelled || (finished && read >= samples.count)
    }
}

/// The engine writes a line's audio here (spv_write); `context` is the Line.
private func write(_ context: UnsafeMutableRawPointer?, _ samples: UnsafePointer<Float>?, _ count: Int) -> Bool {
    guard let context else { return false }
    let line = Unmanaged<Line>.fromOpaque(context).takeUnretainedValue()
    guard let samples, count > 0 else { return !line.isCancelled }
    return line.push(UnsafeBufferPointer(start: samples, count: count))
}

public final class SpokenVoicesUnit: AVSpeechSynthesisProviderAudioUnit {
    private var busses: AUAudioUnitBusArray!
    private let outputBus: AUAudioUnitBus
    private let current = OSAllocatedUnfairLock<Line?>(initialState: nil)
    private let worker = DispatchQueue(label: "ee.sahnet.spokenplayers.voicepack.speak", qos: .userInitiated)

    public override init(componentDescription: AudioComponentDescription,
                         options: AudioComponentInstantiationOptions = []) throws {
        // Mono, 32-bit float, at the engine's rate (the models' own: 22,050 Hz).
        let format = AVAudioFormat(standardFormatWithSampleRate: Double(spv_sample_rate()), channels: 1)!
        outputBus = try AUAudioUnitBus(format: format)
        try super.init(componentDescription: componentDescription, options: options)
        busses = AUAudioUnitBusArray(audioUnit: self, busType: .output, busses: [outputBus])
        maximumFramesToRender = 4096
    }

    public override var outputBusses: AUAudioUnitBusArray { busses }

    /// The installed voices. macOS asks for them also just to list them, so nothing is loaded here.
    public override var speechVoices: [AVSpeechSynthesisProviderVoice] {
        get {
            Engine.voices().map { voice in
                let provided = AVSpeechSynthesisProviderVoice(name: voice.name, identifier: voice.model,
                                                              primaryLanguages: ["en-US"], supportedLanguages: ["en-US"])
                provided.gender = voice.female ? .female : .male
                provided.age = 30
                provided.version = "1.0"
                return provided
            }
        }
        set {}
    }

    public override func synthesizeSpeechRequest(_ request: AVSpeechSynthesisProviderRequest) {
        let line = Line()
        current.withLock { previous in
            previous?.cancel()
            previous = line
        }
        // The voice's identifier is its model's folder (apps see it with the extension's id in front).
        let model = request.voice.identifier.split(separator: ".").last.map(String.init) ?? request.voice.identifier
        let ssml = request.ssmlRepresentation
        worker.async {
            defer { line.finish() }
            if line.isCancelled { return }
            _ = Engine.ready
            let context = Unmanaged.passRetained(line)
            defer { context.release() }
            let result = spv_speak(model, ssml, write, context.toOpaque())
            if result != 0 {
                log.error("could not speak with \(model, privacy: .public): \(result)")
            }
        }
    }

    public override func cancelSpeechRequest() {
        current.withLock { line in
            line?.cancel()
            line = nil
        }
    }

    public override var internalRenderBlock: AUInternalRenderBlock {
        let current = self.current
        return { flags, _, frameCount, _, outputData, _, _ in
            let buffers = UnsafeMutableAudioBufferListPointer(outputData)
            guard buffers.count > 0, let out = buffers[0].mData?.assumingMemoryBound(to: Float.self) else {
                return kAudioUnitErr_InvalidParameter
            }
            buffers[0].mDataByteSize = frameCount * UInt32(MemoryLayout<Float>.size)
            guard let line = current.withLock({ $0 }) else {
                out.update(repeating: 0, count: Int(frameCount))
                flags.pointee = .offlineUnitRenderAction_Complete
                return noErr
            }
            if line.render(out, Int(frameCount)) {
                flags.pointee = .offlineUnitRenderAction_Complete
                current.withLock { if $0 === line { $0 = nil } }
            }
            return noErr
        }
    }
}

/// The extension's principal class (Info.plist): makes the Audio Unit.
public final class AudioUnitFactory: NSObject, AUAudioUnitFactory {
    public func beginRequest(with context: NSExtensionContext) {}

    @objc public func createAudioUnit(with description: AudioComponentDescription) throws -> AUAudioUnit {
        try SpokenVoicesUnit(componentDescription: description, options: [])
    }
}
