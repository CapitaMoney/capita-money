// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – iPhone shell: the card of a person without a phone
// (docs/adr/0195-card-with-pin.md), with Core NFC. Same calls and answers as
// the Android shell's CapitaCardPlugin.
//
// Carries bytes to a card at the back of the phone and its answers back, no
// more: what the commands mean is the matter of app/native/card.js and its
// card programs. The PIN of the person is among these bytes, so nothing here
// is written down, kept or logged. An iPhone opens only programs named in
// App/Info.plist (select-identifiers).

import Capacitor
import CoreNFC
import Foundation

@objc(CapitaCardPlugin)
public class CapitaCardPlugin: CAPPlugin, CAPBridgedPlugin, NFCTagReaderSessionDelegate {
    public let identifier = "CapitaCardPlugin"
    public let jsName = "CapitaCard"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "status", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "open", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "send", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "close", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "cancel", returnType: CAPPluginReturnPromise)
    ]

    // state only on the main thread: calls arrive on the plugin's queue
    private var session: NFCTagReaderSession?
    private var pending: CAPPluginCall?
    private var program = Data()
    private var done = ""
    private var card: NFCISO7816Tag?

    /// iPhones cannot switch NFC off: a reader is either there or not.
    @objc func status(_ call: CAPPluginCall) {
        let nfc = NFCTagReaderSession.readingAvailable
        call.resolve(["nfc": nfc, "enabled": nfc])
    }

    /// Waits for a card with the program `program` (hex) and opens it. `hold`
    /// and `done`: what the system's sheet says meanwhile and at the end.
    @objc func open(_ call: CAPPluginCall) {
        guard NFCTagReaderSession.readingAvailable else {
            call.reject("This phone cannot read cards.", "no-reader"); return
        }
        guard let wanted = Self.bytes(call.getString("program")), (5...16).contains(wanted.count) else {
            call.reject("Which program?", "no-program"); return
        }
        DispatchQueue.main.async { [self] in
            drop("cancelled")
            guard let s = NFCTagReaderSession(pollingOption: [.iso14443], delegate: self, queue: .main) else {
                call.reject("This phone cannot read cards.", "no-reader"); return
            }
            program = wanted
            done = call.getString("done") ?? ""
            pending = call
            session = s
            s.alertMessage = call.getString("hold") ?? ""
            s.begin()
        }
    }

    /// One command `apdu` (hex); answers what the card says, its last two bytes the status word.
    @objc func send(_ call: CAPPluginCall) {
        guard let bytes = Self.bytes(call.getString("apdu")), let apdu = NFCISO7816APDU(data: bytes) else {
            call.reject("No command.", "unread"); return
        }
        DispatchQueue.main.async { [self] in
            guard let card else { call.reject("No card lies there.", "unread"); return }
            card.sendCommand(apdu: apdu) { data, sw1, sw2, error in
                if error != nil { call.reject("The card is gone.", "unread"); return }
                call.resolve(["answer": (data + Data([sw1, sw2])).map { String(format: "%02x", $0) }.joined()])
            }
        }
    }

    /// Lets the card go; with `ok` the sheet says that the card can be taken away.
    @objc func close(_ call: CAPPluginCall) {
        let ok = call.getBool("ok") ?? false
        DispatchQueue.main.async { [self] in
            if ok { session?.alertMessage = done }
            drop("cancelled")
            call.resolve()
        }
    }

    /// Stops waiting for a card; one that lies there is let go.
    @objc func cancel(_ call: CAPPluginCall) {
        DispatchQueue.main.async { [self] in
            drop("cancelled")
            call.resolve()
        }
    }

    /// Forgets the card, closes the sheet and answers whoever waits.
    private func drop(_ code: String) {
        let waits = pending, open = session
        pending = nil
        session = nil
        card = nil
        open?.invalidate()
        waits?.reject("No card.", code)
    }

    public func tagReaderSessionDidBecomeActive(_ session: NFCTagReaderSession) {}

    /// The person closed the sheet, or its minute is over.
    public func tagReaderSession(_ session: NFCTagReaderSession, didInvalidateWithError error: Error) {
        guard session === self.session else { return }
        drop("cancelled")
    }

    public func tagReaderSession(_ session: NFCTagReaderSession, didDetect tags: [NFCTag]) {
        guard session === self.session, pending != nil else { return }
        guard tags.count == 1, let tag = tags.first, case let .iso7816(found) = tag else {
            drop("no-program"); return
        }
        session.connect(to: tag) { [weak self] error in
            guard let self, session === self.session, self.pending != nil else { return }
            if error != nil { self.drop("unread"); return }
            let select = NFCISO7816APDU(instructionClass: 0, instructionCode: 0xa4, p1Parameter: 4, p2Parameter: 0,
                                        data: self.program, expectedResponseLength: 256)
            found.sendCommand(apdu: select) { _, sw1, sw2, error in
                guard session === self.session, let call = self.pending else { return }
                if error != nil { self.drop("unread"); return }
                // 61xx: it is there and has more to say of itself.
                guard sw1 == 0x61 || (sw1 == 0x90 && sw2 == 0) else { self.drop("no-program"); return }
                self.pending = nil
                self.card = found
                call.resolve()
            }
        }
    }

    private static func bytes(_ hex: String?) -> Data? {
        guard let hex, hex.count % 2 == 0 else { return nil }
        var out = Data(), rest = Substring(hex)
        while !rest.isEmpty {
            guard let byte = UInt8(rest.prefix(2), radix: 16) else { return nil }
            out.append(byte)
            rest = rest.dropFirst(2)
        }
        return out
    }
}
