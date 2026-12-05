// Spoken Players Voicepack for macOS: a window to install, update and remove the voices; or, with
// arguments, the same from the Terminal:
//
//   "Spoken Players Voicepack.app/Contents/MacOS/Spoken Players Voicepack" --game forever
//       --game retail|forever|all   installs (or updates) that game's voices, no questions asked
//       --test                       checks that macOS lists the voices and that they speak (silently)
//       --uninstall                  takes the voices out
//       --status                     says what is installed

import AppKit
import AVFoundation

// ---- From the Terminal ----

func terminal(_ arguments: [String]) -> Never {
    let installer = Installer { text, fraction in
        let percent = fraction.map { String(format: "[%3.0f%%] ", $0 * 100) } ?? ""
        print(percent + text.replacingOccurrences(of: "\n", with: " "))
        fflush(stdout)
    }
    let usage = "usage: \(arguments[0]) [--game retail|forever|all] [--test] [--uninstall] [--status]"
    Task {
        do {
            var index = 1
            var ran = false
            while index < arguments.count {
                switch arguments[index] {
                case "--game":
                    index += 1
                    guard index < arguments.count, let game = Game(rawValue: arguments[index]) else { throw Failure.message(usage) }
                    try await installer.install(game: game)
                    print(try await installer.test())
                case "--test":
                    print(try await installer.test())
                case "--uninstall":
                    try installer.uninstall()
                case "--status":
                    let models = installer.installedModels()
                    print("Voices in \(Installer.root.path): \(models.count) (\(installer.lastGame?.title ?? "no game chosen"))")
                    print("macOS lists \(installer.listedVoices().count) of them.")
                    print("Models from \(Installer.source), commit \(installer.revision).")
                default:
                    throw Failure.message(usage)
                }
                ran = true
                index += 1
            }
            if !ran { throw Failure.message(usage) }
            exit(0)
        } catch {
            FileHandle.standardError.write(((error as? LocalizedError)?.errorDescription ?? "\(error)").appending("\n").data(using: .utf8)!)
            exit(1)
        }
    }
    dispatchMain()
}

let arguments = CommandLine.arguments.filter { !$0.hasPrefix("-psn_") }
if arguments.count > 1 && !arguments[1].hasPrefix("-NS") {
    terminal(arguments)
}

// ---- The window ----

final class Controller: NSObject, NSApplicationDelegate, NSWindowDelegate, @unchecked Sendable {
    var window: NSWindow!
    let gamePicker = NSPopUpButton()
    let installButton = NSButton(title: "Install", target: nil, action: nil)
    let uninstallButton = NSButton(title: "Uninstall", target: nil, action: nil)
    let progress = NSProgressIndicator()
    let status = NSTextField(wrappingLabelWithString: "")
    lazy var installer = Installer { [weak self] text, fraction in
        DispatchQueue.main.async { self?.show(text, fraction) }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let title = NSTextField(labelWithString: "Spoken Players Voicepack")
        title.font = .boldSystemFont(ofSize: 16)
        let about = NSTextField(wrappingLabelWithString:
            "The race voices of the Spoken Players addon, for World of Warcraft on this Mac. Choose the game you play: "
            + "its voices are downloaded from Hugging Face (about 1.5 GB for WoW Forever, 3.5 GB for both) and "
            + "installed as macOS voices, which WoW speaks with. Close WoW first, and start it again afterwards.")
        let link = NSButton(title: Installer.source, target: self, action: #selector(openSource))
        link.isBordered = false
        link.contentTintColor = .linkColor

        // A first item asks for the game until one is chosen; the games follow it.
        gamePicker.addItem(withTitle: "Choose your game")
        for game in Game.allCases { gamePicker.addItem(withTitle: game.title) }
        if let last = installer.lastGame, let index = Game.allCases.firstIndex(of: last) {
            gamePicker.selectItem(at: index + 1)
        } else {
            gamePicker.selectItem(at: 0)
        }
        let gameRow = NSStackView(views: [NSTextField(labelWithString: "Game:"), gamePicker])

        installButton.target = self
        installButton.action = #selector(install)
        installButton.keyEquivalent = "\r"
        uninstallButton.target = self
        uninstallButton.action = #selector(uninstall)
        let buttons = NSStackView(views: [uninstallButton, NSView(), installButton])

        progress.isIndeterminate = false
        progress.minValue = 0
        progress.maxValue = 1
        progress.style = .bar
        status.textColor = .secondaryLabelColor
        status.font = .systemFont(ofSize: 11)

        let stack = NSStackView(views: [title, about, link, gameRow, progress, status, buttons])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 12
        stack.edgeInsets = NSEdgeInsets(top: 20, left: 20, bottom: 20, right: 20)
        for view in [about, progress, status, buttons] {
            view.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -40).isActive = true
        }

        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: 300),
                          styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.title = "Spoken Players Voicepack"
        window.contentView = stack
        window.delegate = self
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        if installer.isTranslocated {
            show("Move this app to your Applications folder first, then open it from there.", nil)
            installButton.isEnabled = false
            uninstallButton.isEnabled = false
        } else {
            let models = installer.installedModels()
            installButton.title = models.isEmpty ? "Install" : "Update"
            uninstallButton.isEnabled = !models.isEmpty
            let message = models.isEmpty ? "No voices installed yet."
                : "\(models.count) voices installed (\(installer.lastGame?.title ?? "?"))."
            show(message, 0)
            // Opened again (after an update of the app, say), it registers the voices where the app is now.
            if !models.isEmpty {
                busy(true)
                DispatchQueue.global().async {
                    try? Installer { _, _ in }.register()
                    DispatchQueue.main.async {
                        self.show(message, 0)
                        self.busy(false)
                    }
                }
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func show(_ text: String, _ fraction: Double?) {
        status.stringValue = text
        if let fraction {
            progress.isIndeterminate = false
            progress.doubleValue = fraction
            progress.stopAnimation(nil)
        } else {
            progress.isIndeterminate = true
            progress.startAnimation(nil)
        }
    }

    func busy(_ working: Bool) {
        installButton.isEnabled = !working
        uninstallButton.isEnabled = !working
        gamePicker.isEnabled = !working
        if !working { progress.stopAnimation(nil); progress.isIndeterminate = false }
    }

    @objc func openSource() {
        NSWorkspace.shared.open(URL(string: Installer.source)!)
    }

    @objc func install() {
        let index = gamePicker.indexOfSelectedItem - 1
        guard Game.allCases.indices.contains(index) else {
            show("Choose your game first.", 0)
            return
        }
        let game = Game.allCases[index]
        busy(true)
        Task.detached { [installer] in
            do {
                try await installer.install(game: game)
                let result = try await installer.test()
                await MainActor.run {
                    self.show("Done: \(result) Start WoW (restart it if it was open) and type /sp.", 1)
                    self.installButton.title = "Update"
                    self.busy(false)
                }
            } catch {
                await MainActor.run {
                    self.show((error as? LocalizedError)?.errorDescription ?? "\(error)", 0)
                    self.busy(false)
                }
            }
        }
    }

    @objc func uninstall() {
        busy(true)
        Task.detached { [installer] in
            do {
                try installer.uninstall()
            } catch {
                await MainActor.run { self.show((error as? LocalizedError)?.errorDescription ?? "\(error)", 0) }
            }
            await MainActor.run {
                let models = installer.installedModels()
                self.busy(false)
                self.installButton.title = models.isEmpty ? "Install" : "Update"
                self.uninstallButton.isEnabled = !models.isEmpty
            }
        }
    }
}

let app = NSApplication.shared
let controller = Controller()
app.delegate = controller
app.setActivationPolicy(.regular)
app.mainMenu = {
    let menu = NSMenu()
    let appItem = NSMenuItem()
    appItem.submenu = NSMenu()
    appItem.submenu?.addItem(withTitle: "Quit Spoken Players Voicepack", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    menu.addItem(appItem)
    return menu
}()
app.run()
