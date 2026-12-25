// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – iPhone shell: direct ways to other phones
// (docs/adr/0150-phone-network.md). Carries batches of bytes between the page
// (app/native/net.js) and the native network part
// (crates/capita-phone-net) and does not look into them; tells the native
// part whether the phone is on Wi-Fi and on power. Runs only while the app
// does. A build without the library (app/scripts/build-phone-net.sh) says so,
// and the app goes on over relays.

import Capacitor
import Foundation
import Network
import UIKit
#if canImport(CapitaPhoneNet)
import CapitaPhoneNet
#endif

@objc(CapitaNetPlugin)
public class CapitaNetPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "CapitaNetPlugin"
    public let jsName = "CapitaNet"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "status", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "start", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "send", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "stop", returnType: CAPPluginReturnPromise)
    ]

    #if canImport(CapitaPhoneNet)
    /// A batch is at most 512 KiB (`MAX_BATCH`), as text a third more.
    private static let most = 700_000

    /// Guards what follows: calls, the network's and the battery's news come
    /// on different threads.
    private let lock = NSLock()
    private var line: UInt64 = 0
    private var wifi = false
    private var power = false
    private var monitor: NWPathMonitor?

    private func locked<T>(_ work: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return work()
    }

    private func now(wifi: Bool? = nil, power: Bool? = nil) {
        locked {
            let before = (self.wifi, self.power)
            self.wifi = wifi ?? self.wifi
            self.power = power ?? self.power
            if line != 0 && before != (self.wifi, self.power) { capita_net_state(line, self.wifi, self.power) }
        }
    }

    private func changed() {
        locked { if line != 0 { capita_net_changed(line) } }
    }

    @objc private func batteryChanged() {
        let state = UIDevice.current.batteryState
        now(power: state == .charging || state == .full)
    }

    /// iOS closes sockets while the app is behind another.
    @objc private func backAgain() { changed() }

    /// What the phone says about itself is heard only once somebody uses this.
    private func watch() {
        guard monitor == nil else { return }
        let new = NWPathMonitor()
        new.pathUpdateHandler = { [weak self] path in
            let here = path.usesInterfaceType(.wifi) || path.usesInterfaceType(.wiredEthernet)
            self?.now(wifi: path.status == .satisfied && here && !path.isExpensive && !path.isConstrained)
            self?.changed()
        }
        monitor = new
        new.start(queue: DispatchQueue(label: "capita-net-path"))
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            UIDevice.current.isBatteryMonitoringEnabled = true
            let news = NotificationCenter.default
            news.addObserver(self, selector: #selector(self.batteryChanged), name: UIDevice.batteryStateDidChangeNotification, object: nil)
            news.addObserver(self, selector: #selector(self.backAgain), name: UIApplication.didBecomeActiveNotification, object: nil)
            self.batteryChanged()
        }
    }

    private func end() {
        locked {
            if line != 0 { capita_net_stop(line) }
            line = 0
        }
    }

    deinit {
        monitor?.cancel()
        NotificationCenter.default.removeObserver(self)
        end()
    }

    /// Where files for passing on lie: not in the phone's backups.
    private static func folder() -> String? {
        let all = FileManager.default
        guard var dir = all.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
            .appendingPathComponent("files", isDirectory: true) else { return nil }
        do {
            try all.createDirectory(at: dir, withIntermediateDirectories: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try dir.setResourceValues(values)
            return dir.path
        } catch {
            return nil
        }
    }

    /// Whether the native part is there: { there }.
    @objc func status(_ call: CAPPluginCall) {
        call.resolve(["there": true])
    }

    /// A new line, { line }; the one before ends. What it says comes as "data" events.
    @objc func start(_ call: CAPPluginCall) {
        end()
        let dir = Array((CapitaNetPlugin.folder() ?? "").utf8)
        // No folder: nothing is passed on.
        let number = dir.isEmpty ? capita_net_start(nil, 0) : capita_net_start(dir, dir.count)
        guard number != 0 else {
            call.reject("No native network.", "not-started"); return
        }
        locked {
            line = number
            capita_net_state(number, wifi, power)
        }
        watch()
        let thread = Thread { [weak self] in
            var len = 0
            while let bytes = capita_net_next(number, &len) {
                let text = Data(bytes: bytes, count: len).base64EncodedString()
                capita_net_free(bytes, len)
                guard let self else { break }
                self.notifyListeners("data", data: ["line": Int(number), "data": text])
            }
            // No data: the line is over.
            self?.notifyListeners("data", data: ["line": Int(number)])
        }
        thread.name = "capita-net-line"
        thread.start()
        call.resolve(["line": Int(number)])
    }

    /// A batch of the page: { line, data (base64) }.
    @objc func send(_ call: CAPPluginCall) {
        guard let given = call.getInt("line"), let number = UInt64(exactly: given),
              let text = call.getString("data"), text.utf8.count <= CapitaNetPlugin.most,
              let data = Data(base64Encoded: text) else {
            call.reject("No batch.", "no-batch"); return
        }
        guard locked({ number == line }) else {
            call.reject("This line is over.", "over"); return
        }
        let bytes = [UInt8](data)
        capita_net_heard(number, bytes, bytes.count)
        call.resolve()
    }

    /// Ends the line: { line }.
    @objc func stop(_ call: CAPPluginCall) {
        if let given = call.getInt("line"), let number = UInt64(exactly: given), locked({ number == line }) { end() }
        call.resolve()
    }
    #else
    @objc func status(_ call: CAPPluginCall) { call.resolve(["there": false]) }
    @objc func start(_ call: CAPPluginCall) { call.reject("No native network.", "not-there") }
    @objc func send(_ call: CAPPluginCall) { call.reject("No native network.", "not-there") }
    @objc func stop(_ call: CAPPluginCall) { call.resolve() }
    #endif
}
