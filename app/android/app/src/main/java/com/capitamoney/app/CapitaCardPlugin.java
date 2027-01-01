// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – Android shell: the card of a person without a phone
// (docs/adr/0195-card-with-pin.md).
//
// Carries bytes to a card at the back of the phone and its answers back, no
// more: what the commands mean is the matter of app/native/card.js and its
// card programs. The PIN of the person is among these bytes, so nothing here
// is written down, kept or logged.

package com.capitamoney.app;

import android.nfc.NfcAdapter;
import android.nfc.Tag;
import android.nfc.tech.IsoDep;

import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;

import java.io.IOException;

@CapacitorPlugin(name = "CapitaCard")
public class CapitaCardPlugin extends Plugin {
    /** Making a key takes a card some seconds. */
    private static final int PATIENCE_MS = 20_000;
    private static final int OK = 0x9000;

    /** The call that waits for a card. */
    private PluginCall pending;
    private byte[] program;
    /** The card that lies there. */
    private IsoDep card;

    /** Whether the phone can read cards at all, and whether NFC is switched on. */
    @PluginMethod
    public void status(PluginCall call) {
        NfcAdapter adapter = NfcAdapter.getDefaultAdapter(getContext());
        JSObject out = new JSObject();
        out.put("nfc", adapter != null);
        out.put("enabled", adapter != null && adapter.isEnabled());
        call.resolve(out);
    }

    /** Waits for a card with the program `program` (hex) and opens it. */
    @PluginMethod
    public void open(PluginCall call) {
        NfcAdapter adapter = NfcAdapter.getDefaultAdapter(getContext());
        if (adapter == null) { call.reject("This phone cannot read cards.", "no-reader"); return; }
        if (!adapter.isEnabled()) { call.reject("NFC is switched off.", "nfc-off"); return; }
        byte[] wanted = bytes(call.getString("program"));
        if (wanted == null || wanted.length < 5 || wanted.length > 16) { call.reject("Which program?", "no-program"); return; }
        synchronized (this) {
            drop("cancelled");
            program = wanted;
            pending = call;
            call.setKeepAlive(true);
        }
        int flags = NfcAdapter.FLAG_READER_NFC_A | NfcAdapter.FLAG_READER_NFC_B | NfcAdapter.FLAG_READER_SKIP_NDEF_CHECK;
        adapter.enableReaderMode(getActivity(), this::onTag, flags, null);
    }

    /** One command `apdu` (hex); answers what the card says, its last two bytes the status word. */
    @PluginMethod
    public void send(PluginCall call) {
        byte[] apdu = bytes(call.getString("apdu"));
        IsoDep iso;
        synchronized (this) { iso = card; }
        if (iso == null || apdu == null || apdu.length < 4) { call.reject("No card lies there.", "unread"); return; }
        try {
            JSObject out = new JSObject();
            out.put("answer", hex(iso.transceive(apdu)));
            call.resolve(out);
        } catch (IOException | RuntimeException gone) {
            call.reject("The card is gone.", "unread");
        }
    }

    /** Lets the card go. */
    @PluginMethod
    public void close(PluginCall call) {
        stop();
        call.resolve();
    }

    /** Stops waiting for a card; one that lies there is let go. */
    @PluginMethod
    public void cancel(PluginCall call) {
        stop();
        call.resolve();
    }

    /** The app is left: whoever takes the phone next finds no open card. */
    @Override
    protected void handleOnPause() {
        super.handleOnPause();
        stop();
    }

    private void stop() {
        synchronized (this) { drop("cancelled"); }
        NfcAdapter adapter = NfcAdapter.getDefaultAdapter(getContext());
        if (adapter != null && getActivity() != null) adapter.disableReaderMode(getActivity());
    }

    /** Forgets the card and answers whoever waits. Called with the lock held. */
    private void drop(String code) {
        if (pending != null) {
            pending.reject("No card.", code);
            pending.setKeepAlive(false);
            pending.release(getBridge());
            pending = null;
        }
        if (card != null) {
            try { card.close(); } catch (IOException | RuntimeException gone) { /* it is away already */ }
            card = null;
        }
    }

    private void onTag(Tag tag) {
        IsoDep iso = IsoDep.get(tag);
        byte[] wanted;
        synchronized (this) {
            if (pending == null || iso == null) return;
            wanted = program;
        }
        String fault = null;
        try {
            iso.connect();
            iso.setTimeout(PATIENCE_MS);
            byte[] select = new byte[6 + wanted.length];
            select[1] = (byte) 0xa4;
            select[2] = 4;
            select[4] = (byte) wanted.length;
            System.arraycopy(wanted, 0, select, 5, wanted.length);
            byte[] answer = iso.transceive(select);
            int n = answer.length;
            // 61xx: it is there and has more to say of itself.
            if (n < 2 || (answer[n - 2] != 0x61 && ((answer[n - 2] & 0xff) << 8 | (answer[n - 1] & 0xff)) != OK)) fault = "no-program";
        } catch (IOException | RuntimeException gone) {
            fault = "unread";
        }
        synchronized (this) {
            if (pending == null || fault != null) {
                try { iso.close(); } catch (IOException | RuntimeException gone) { /* it is away already */ }
                if (fault != null) drop(fault);
                return;
            }
            card = iso;
            PluginCall call = pending;
            pending = null;
            call.resolve();
            call.setKeepAlive(false);
            call.release(getBridge());
        }
    }

    private static byte[] bytes(String hex) {
        if (hex == null || hex.length() % 2 != 0) return null;
        byte[] out = new byte[hex.length() / 2];
        for (int i = 0; i < out.length; i++) {
            int high = Character.digit(hex.charAt(2 * i), 16);
            int low = Character.digit(hex.charAt(2 * i + 1), 16);
            if (high < 0 || low < 0) return null;
            out[i] = (byte) (high << 4 | low);
        }
        return out;
    }

    private static String hex(byte[] bytes) {
        StringBuilder out = new StringBuilder(2 * bytes.length);
        for (byte b : bytes) out.append(Character.forDigit((b >> 4) & 15, 16)).append(Character.forDigit(b & 15, 16));
        return out.toString();
    }
}
