// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – Android shell: the door to the native network part
// (crates/capita-phone-net/src/door.rs, docs/adr/0150-phone-network.md).
// Lines are numbers; one that is wrong or over does nothing.

package com.capitamoney.app;

final class CapitaNet {

    /** Whether this build brings the library for this phone's processor. */
    static final boolean THERE = load();

    private CapitaNet() {}

    private static boolean load() {
        try {
            System.loadLibrary("capita_phone_net");
            return true;
        } catch (UnsatisfiedLinkError | SecurityException e) {
            return false;
        }
    }

    /** Starts a line; files for passing on may lie in `dir`. 0: not possible. */
    static native long start(String dir);

    /** Hands over a batch of the page. */
    static native void heard(long line, byte[] batch);

    /** Waits for the next batch for the page; null: the line is over. */
    static native byte[] next(long line);

    /** How the phone is connected: Wi-Fi that costs nothing by the byte, power. */
    static native void state(long line, boolean wifi, boolean power);

    /** The phone has another network now. */
    static native void changed(long line);

    /** Ends a line. */
    static native void stop(long line);
}
