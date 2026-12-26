package world.desktop;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

public final class DeviceVault {
    static { System.loadLibrary("wd_ffi"); }
    private final SharedPreferences storage;
    private final SecretKey key;
    private native boolean install();
    public DeviceVault(Context context) throws Exception {
        storage = context.getSharedPreferences("wd-vault", Context.MODE_PRIVATE);
        KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        String alias = "WorldDesktop.v1";
        if (!ks.containsAlias(alias)) {
            if (!storage.getAll().isEmpty()) throw new SecurityException("Missing key");
            KeyGenerator gen = KeyGenerator.getInstance("AES","AndroidKeyStore");
            gen.init(new KeyGenParameterSpec.Builder(alias,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
            gen.generateKey();
        }
        key = (SecretKey)ks.getKey(alias,null);
        if (!install()) throw new SecurityException("Vault registration failed");
    }
    public synchronized void save(String name, byte[] value) throws Exception {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE,key);
        c.updateAAD(name.getBytes(StandardCharsets.UTF_8));
        byte[] ciphertext = c.doFinal(value);
        if (c.getIV().length != 12) throw new SecurityException();
        byte[] blob = ByteBuffer.allocate(12+ciphertext.length).put(c.getIV()).put(ciphertext).array();
        if (!storage.edit().putString(name,Base64.encodeToString(blob,Base64.NO_WRAP)).commit())
            throw new java.io.IOException();
    }
    public synchronized byte[] load(String name) throws Exception {
        String stored = storage.getString(name,null);
        if (stored == null) return null;
        byte[] blob = Base64.decode(stored, Base64.NO_WRAP);
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.DECRYPT_MODE,key,new GCMParameterSpec(128,blob,0,12));
        c.updateAAD(name.getBytes(StandardCharsets.UTF_8));
        return c.doFinal(blob,12,blob.length-12);
    }
}
