// SPDX-License-Identifier: AGPL-3.0-only
// Capita Money – Android shell: the phone check of a verification
// (docs/adr/0024-hardware-keys-checked-phones.md).
//
// For each verification a fresh P-256 session key is made in the Keystore
// with the identity service's nonce as attestation challenge. Its
// certificate chain – from the phone's security chip up to Google's
// hardware attestation root – says where the key lives, whether the phone's
// system is the one its maker signed, and which app (package + signing
// certificate) asked. The service checks it offline (crates/capita-attest);
// nothing is asked of Google, so phones without Google services work too.
// The session key then signs the request digest and is deleted.
//
// Also here: saving a copy of a bought file (docs/adr/0183), which the web
// view cannot do. Android's own screen asks where; the app gets no right to
// any other file.

package com.capitamoney.app;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.security.keystore.StrongBoxUnavailableException;
import android.util.Base64;

import androidx.activity.result.ActivityResult;

import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.ActivityCallback;
import com.getcapacitor.annotation.CapacitorPlugin;

import java.io.IOException;
import java.io.OutputStream;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.Signature;
import java.security.spec.ECGenParameterSpec;

@CapacitorPlugin(name = "CapitaPhone")
public class CapitaPhonePlugin extends Plugin {

    static final String ALIAS = "capita-session";

    private static KeyGenParameterSpec spec(byte[] nonce, boolean inStrongBox) {
        KeyGenParameterSpec.Builder b = new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(new ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setAttestationChallenge(nonce);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) b.setIsStrongBoxBacked(inStrongBox);
        return b.build();
    }

    /** Makes the session key for the nonce (base64). Answers its certificate chain (DER, base64, key first). */
    @PluginMethod
    public void sessionKey(PluginCall call) {
        String nonce = call.getString("nonce");
        if (nonce == null) { call.reject("No nonce.", "no-nonce"); return; }
        byte[] challenge = Base64.decode(nonce, Base64.DEFAULT);
        try {
            KeyStore ks = CapitaKeyPlugin.keyStore();
            ks.deleteEntry(ALIAS);
            KeyPairGenerator g = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore");
            boolean strong = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
                && getContext().getPackageManager().hasSystemFeature(android.content.pm.PackageManager.FEATURE_STRONGBOX_KEYSTORE);
            try {
                g.initialize(spec(challenge, strong));
                g.generateKeyPair();
            } catch (StrongBoxUnavailableException e) {
                g.initialize(spec(challenge, false));
                g.generateKeyPair();
            }
            JSObject out = new JSObject();
            out.put("chain", CapitaKeyPlugin.chain(ks, ALIAS));
            call.resolve(out);
        } catch (Exception e) {
            call.reject("This phone cannot prove that it is genuine: " + e.getMessage(), "no-attestation");
        }
    }

    /** Signs the request digest (base64) with the session key, then deletes the key. */
    @PluginMethod
    public void signSession(PluginCall call) {
        String digest = call.getString("digest");
        if (digest == null) { call.reject("Nothing to sign.", "no-digest"); return; }
        try {
            KeyStore ks = CapitaKeyPlugin.keyStore();
            PrivateKey key = (PrivateKey) ks.getKey(ALIAS, null);
            if (key == null) { call.reject("No session key; start again.", "no-session"); return; }
            Signature s = Signature.getInstance("SHA256withECDSA");
            s.initSign(key);
            s.update(Base64.decode(digest, Base64.DEFAULT));
            JSObject out = new JSObject();
            out.put("signature", CapitaKeyPlugin.b64(s.sign()));
            ks.deleteEntry(ALIAS);
            call.resolve(out);
        } catch (Exception e) {
            call.reject("Signing failed: " + e.getMessage(), "sign-failed");
        }
    }

    /** The copy that is being written, and where. */
    private OutputStream copy;
    private Uri copyAt;
    /** Whether the place was made for this copy: only then it may go again. */
    private boolean copyIsNew;

    /** Asks where a copy goes (`name`, `mime`). Answers { chosen }: false when the person changed their mind. */
    @PluginMethod
    public void saveFile(PluginCall call) {
        String name = call.getString("name");
        if (name == null || name.isEmpty()) { call.reject("No name.", "no-name"); return; }
        Intent ask = new Intent(Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(call.getString("mime", "application/octet-stream"))
            .putExtra(Intent.EXTRA_TITLE, name);
        try {
            startActivityForResult(call, ask, "copyChosen");
        } catch (android.content.ActivityNotFoundException e) {
            call.reject("This phone has no place for files.", "no-files");
        }
    }

    @ActivityCallback
    private void copyChosen(PluginCall call, ActivityResult result) {
        Intent data = result.getData();
        Uri at = result.getResultCode() == Activity.RESULT_OK && data != null ? data.getData() : null;
        if (call == null || call.getCallbackId().equals(PluginCall.CALLBACK_ID_DANGLING)) {
            // The app was started anew meanwhile: nobody writes this copy any more.
            if (at != null && isEmpty(at)) delete(at);
            return;
        }
        JSObject out = new JSObject();
        out.put("chosen", at != null);
        if (at == null) { call.resolve(out); return; }
        try {
            endCopy(false);
            copyAt = at;
            copyIsNew = isEmpty(at);
            // "t": a file that was there before and longer leaves nothing behind.
            copy = getContext().getContentResolver().openOutputStream(at, "wt");
            if (copy == null) throw new IOException("no stream");
            call.resolve(out);
        } catch (Exception e) {
            endCopy(false);
            call.reject("Not saved: " + e.getMessage(), "not-saved");
        }
    }

    /** The next piece of the copy (`data`, base64). */
    @PluginMethod
    public void savePiece(PluginCall call) {
        String data = call.getString("data");
        if (copy == null || data == null) { call.reject("Nothing to write to.", "not-saved"); return; }
        try {
            copy.write(Base64.decode(data, Base64.DEFAULT));
            call.resolve();
        } catch (Exception e) {
            call.reject("Not saved: " + e.getMessage(), "not-saved");
        }
    }

    /** The copy is whole (`whole`), or what is there of it goes. */
    @PluginMethod
    public void saveEnd(PluginCall call) {
        boolean whole = Boolean.TRUE.equals(call.getBoolean("whole", false));
        if (endCopy(whole) || !whole) call.resolve(); else call.reject("Not saved.", "not-saved");
    }

    private boolean endCopy(boolean whole) {
        boolean good = copy != null;
        try { if (copy != null) copy.close(); } catch (IOException e) { good = false; }
        if (copyAt != null && copyIsNew && !(whole && good)) delete(copyAt);
        copy = null;
        copyAt = null;
        copyIsNew = false;
        return good;
    }

    /** Whether nothing is in it yet; when it cannot be told, it is taken for somebody's file. */
    private boolean isEmpty(Uri at) {
        String[] size = { OpenableColumns.SIZE };
        try (Cursor c = getContext().getContentResolver().query(at, size, null, null, null)) {
            return c != null && c.moveToFirst() && !c.isNull(0) && c.getLong(0) == 0;
        } catch (Exception e) {
            return false;
        }
    }

    private void delete(Uri at) {
        try { DocumentsContract.deleteDocument(getContext().getContentResolver(), at); } catch (Exception e) { /* the person sees it and can delete it */ }
    }
}
