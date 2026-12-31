package world.desktop;

import android.app.*;
import android.media.*;
import android.content.Intent;
import android.net.wifi.WifiManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.*;
import android.content.pm.ServiceInfo;

public final class SessionService extends Service {
    static { System.loadLibrary("wd_ffi"); }
    private native void stopConnections();
    private native void networkChanged();
    private native void audioRoute(boolean focus, int delay, boolean reopen);
    private static SessionService current;
    private static boolean wantPlayback, wantMic;
    private Notification notice;
    private AudioManager manager;
    private AudioFocusRequest focus;
    private boolean audible;
    private int types = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE;
    private void updateRoute(boolean reopen) {
        int delay = 12000;
        // Bluetooth routing is optional and its permission may be revoked mid-session.
        try {
          if (Build.VERSION.SDK_INT < 31 || checkSelfPermission(android.Manifest.permission.BLUETOOTH_CONNECT)
                  == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            for (AudioDeviceInfo d : manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS)) {
            if (d.getType() == AudioDeviceInfo.TYPE_BLUETOOTH_A2DP && manager.isBluetoothA2dpOn())
                delay = 160000;
            if (d.getType() == AudioDeviceInfo.TYPE_BLUETOOTH_SCO && manager.isBluetoothScoOn())
                delay = 60000;
            }
          }
        } catch (SecurityException unavailable) {
            delay = 12000;
        }
        audioRoute(audible,delay,reopen);
    }
    private final AudioDeviceCallback devices = new AudioDeviceCallback() {
        @Override public void onAudioDevicesAdded(AudioDeviceInfo[] d) { updateRoute(true); }
        @Override public void onAudioDevicesRemoved(AudioDeviceInfo[] d) { updateRoute(true); }
    };
    static void audio(boolean listen, boolean mic) {
        if (current != null) current.configureAudio(listen,mic);
        wantPlayback=listen;
        wantMic=mic;
    }
    private void configureAudio(boolean listen,boolean mic) {
        int next = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE;
        if (listen) next |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
        if (mic) next |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
        if (types != next) {
            startForeground(11, notice, next);
            types = next;
        }
        if (listen || mic) {
            if (focus == null) {
                focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                    .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                    .setOnAudioFocusChangeListener(change -> {
                        audible = change == AudioManager.AUDIOFOCUS_GAIN;
                        updateRoute(false);
                    }).build();
                audible = manager.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
            }
        } else if (focus != null) {
            manager.abandonAudioFocusRequest(focus);
            focus=null;
            audible=false;
        }
        updateRoute(false);
    }
    private final ConnectivityManager.NetworkCallback networks = new ConnectivityManager.NetworkCallback() {
        private Network previous;
        @Override public void onAvailable(Network current) {
            if (previous != null && !previous.equals(current)) networkChanged();
            previous = current;
        }
    };
    private PowerManager.WakeLock cpu;
    private WifiManager.WifiLock wifi;
    @Override public IBinder onBind(Intent intent) { return null; }
    @Override public void onCreate() {
        super.onCreate();
        String id = "world-desktop-stream";
        getSystemService(NotificationManager.class).createNotificationChannel(
            new NotificationChannel(id, "Remote display", NotificationManager.IMPORTANCE_LOW));
        PendingIntent stop = PendingIntent.getService(this,0,
            new Intent(this,SessionService.class).setAction("stop"),PendingIntent.FLAG_IMMUTABLE);
        PendingIntent open = PendingIntent.getActivity(this,1,
            new Intent(this,MainActivity.class).setAction(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE);
        Notification n = new Notification.Builder(this,id).setSmallIcon(R.drawable.ic_stat_world)
            .setContentTitle("World Desktop").setContentText("Подключено к ПК • Нажмите, чтобы вернуться")
            .setContentIntent(open)
            .addAction(new Notification.Action.Builder(null,"Отключиться",stop).build())
            .setOngoing(true).build();
        notice=n;
        startForeground(11,n,types);
        manager=getSystemService(AudioManager.class);
        manager.registerAudioDeviceCallback(devices,new Handler(Looper.getMainLooper()));
        current=this;
        try {
            configureAudio(wantPlayback,wantMic);
        } catch (SecurityException denied) {
            wantMic = false;
            configureAudio(wantPlayback, false);
        }
        cpu = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"wd:stream");
        wifi = getApplicationContext().getSystemService(WifiManager.class)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY,"wd:stream");
        getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(networks);
        cpu.acquire();
        wifi.acquire();
    }
    @Override public int onStartCommand(Intent intent,int flags,int startId) {
        if (intent != null && "stop".equals(intent.getAction())) stopSelf();
        return START_NOT_STICKY;
    }
    @Override public void onDestroy() {
        getSystemService(ConnectivityManager.class).unregisterNetworkCallback(networks);
        current=null;
        wantPlayback=wantMic=false;
        manager.unregisterAudioDeviceCallback(devices);
        if (focus!=null) manager.abandonAudioFocusRequest(focus);
        audioRoute(false,0,false);
        stopConnections();
        if (wifi != null && wifi.isHeld()) wifi.release();
        if (cpu != null && cpu.isHeld()) cpu.release();
        super.onDestroy();
    }
}
