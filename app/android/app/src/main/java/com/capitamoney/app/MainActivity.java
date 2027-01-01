// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – Android shell (docs/adr/0023-app-shells-and-hosting.md).
// The web app at https://app.capitamoney.com, served from the app itself,
// plus what browsers lack: the chip reader (CapitaChipPlugin), cards with a
// PIN (CapitaCardPlugin), direct ways to other phones (CapitaNetPlugin) and passkeys inside the web view, with
// the app's identity (Credential Manager).

package com.capitamoney.app;

import android.os.Bundle;
import android.webkit.WebView;

import androidx.activity.OnBackPressedCallback;
import androidx.webkit.WebSettingsCompat;
import androidx.webkit.WebViewFeature;

import com.getcapacitor.BridgeActivity;

public class MainActivity extends BridgeActivity {
    /** Presses the arrow in the app's bar; answers whether there is one. */
    private static final String BACK =
        "(() => { const b = document.getElementById('bar-back');"
        + " if (!b || b.hidden) return false; b.click(); return true; })()";

    @Override
    public void onCreate(Bundle savedInstanceState) {
        registerPlugin(CapitaCardPlugin.class);
        registerPlugin(CapitaChipPlugin.class);
        registerPlugin(CapitaKeyPlugin.class);
        registerPlugin(CapitaNetPlugin.class);
        registerPlugin(CapitaPhonePlugin.class);
        super.onCreate(savedInstanceState);
        WebView view = getBridge().getWebView();
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_AUTHENTICATION)) {
            WebSettingsCompat.setWebAuthenticationSupport(
                view.getSettings(), WebSettingsCompat.WEB_AUTHENTICATION_SUPPORT_FOR_APP);
        }
        // The phone's back button does what the arrow in the bar does. Where
        // the screen has none, the app goes to the background and stays as it
        // is. Without this Android would close the app from every screen.
        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                view.evaluateJavascript(BACK, went -> {
                    if (!"true".equals(went)) moveTaskToBack(true);
                });
            }
        });
    }
}
