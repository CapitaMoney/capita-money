// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – Android shell: direct ways to other phones
// (docs/adr/0150-phone-network.md). Carries batches of bytes between the page
// (app/native/net.js) and the native network part (CapitaNet) and does not
// look into them; tells the native part whether the phone is on Wi-Fi and on
// power. Runs only while the app does.

package com.capitamoney.app;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.BatteryManager;
import android.util.Base64;

import androidx.annotation.NonNull;
import androidx.core.content.ContextCompat;

import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;

import java.io.File;

@CapacitorPlugin(name = "CapitaNet")
public class CapitaNetPlugin extends Plugin {

    /** A batch is at most 512 KiB (`MAX_BATCH`), as text a third more. */
    private static final int MOST = 700_000;

    private volatile long line = 0;
    private boolean wifi = false, power = false;
    private boolean watching = false, over = false;

    private final ConnectivityManager.NetworkCallback network = new ConnectivityManager.NetworkCallback() {
        @Override
        public void onAvailable(@NonNull Network n) { CapitaNetPlugin.this.changed(); }

        @Override
        public void onLinkPropertiesChanged(@NonNull Network n, @NonNull LinkProperties p) { CapitaNetPlugin.this.changed(); }

        @Override
        public void onCapabilitiesChanged(@NonNull Network n, @NonNull NetworkCapabilities c) {
            boolean here = c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                || c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET);
            wifi(here && c.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED));
        }

        @Override
        public void onLost(@NonNull Network n) {
            wifi(false);
            CapitaNetPlugin.this.changed();
        }
    };

    private final BroadcastReceiver battery = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            power(intent.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0);
        }
    };

    private synchronized void wifi(boolean is) {
        if (wifi != is) { wifi = is; tell(); }
    }

    private synchronized void power(boolean is) {
        if (power != is) { power = is; tell(); }
    }

    private void tell() {
        if (line != 0) CapitaNet.state(line, wifi, power);
    }

    private synchronized void changed() {
        if (line != 0) CapitaNet.changed(line);
    }

    /** What the phone says about itself is heard only once somebody uses this. */
    private synchronized void watch() {
        if (watching || over) return;
        watching = true;
        try {
            getContext().getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(network);
        } catch (RuntimeException e) {
            // Nothing is known then: no Wi-Fi, so nothing is passed on.
        }
        ContextCompat.registerReceiver(getContext(), battery,
            new IntentFilter(Intent.ACTION_BATTERY_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED);
    }

    private synchronized void end() {
        if (line != 0) CapitaNet.stop(line);
        line = 0;
    }

    /** Whether the native part is there: { there }. */
    @PluginMethod
    public void status(PluginCall call) {
        JSObject out = new JSObject();
        out.put("there", CapitaNet.THERE);
        call.resolve(out);
    }

    /** A new line, { line }; the one before ends. What it says comes as "data" events. */
    @PluginMethod
    public void start(PluginCall call) {
        if (!CapitaNet.THERE) { call.reject("No native network.", "not-there"); return; }
        end();
        // Not in the phone's backups: files somebody passes on.
        long number = CapitaNet.start(new File(getContext().getNoBackupFilesDir(), "files").getPath());
        if (number == 0) { call.reject("No native network.", "not-started"); return; }
        synchronized (this) {
            if (over) {
                CapitaNet.stop(number);
                call.reject("The app is closing.", "over");
                return;
            }
            line = number;
            tell();
        }
        watch();
        new Thread(() -> {
            byte[] batch;
            while ((batch = CapitaNet.next(number)) != null) {
                JSObject event = new JSObject();
                event.put("line", number);
                event.put("data", Base64.encodeToString(batch, Base64.NO_WRAP));
                notifyListeners("data", event);
            }
            // No data: the line is over.
            JSObject end = new JSObject();
            end.put("line", number);
            notifyListeners("data", end);
        }, "capita-net-line").start();
        JSObject out = new JSObject();
        out.put("line", number);
        call.resolve(out);
    }

    /** A batch of the page: { line, data (base64) }. */
    @PluginMethod
    public void send(PluginCall call) {
        Integer number = call.getInt("line");
        String data = call.getString("data");
        if (number == null || data == null || data.length() > MOST) { call.reject("No batch.", "no-batch"); return; }
        if (number != line) { call.reject("This line is over.", "over"); return; }
        try {
            CapitaNet.heard(number, Base64.decode(data, Base64.NO_WRAP));
        } catch (IllegalArgumentException e) {
            call.reject("No batch.", "no-batch");
            return;
        }
        call.resolve();
    }

    /** Ends the line: { line }. */
    @PluginMethod
    public void stop(PluginCall call) {
        Integer number = call.getInt("line");
        if (number != null && number == line) end();
        call.resolve();
    }

    /** Android may have closed sockets while the app was behind another. */
    @Override
    protected void handleOnResume() {
        changed();
    }

    @Override
    protected synchronized void handleOnDestroy() {
        over = true;
        end();
        if (!watching) return;
        watching = false;
        try {
            getContext().getSystemService(ConnectivityManager.class).unregisterNetworkCallback(network);
        } catch (RuntimeException e) {
            // It was never heard.
        }
        getContext().unregisterReceiver(battery);
    }
}
