package world.desktop;

import android.app.*;
import android.content.Intent;
import android.net.wifi.WifiManager;
import android.os.*;
import android.content.pm.ServiceInfo;

public final class SessionService extends Service {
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
        Notification n = new Notification.Builder(this,id).setSmallIcon(android.R.drawable.ic_menu_view)
            .setContentTitle("World Desktop").setContentText("Remote display connected")
            .addAction(new Notification.Action.Builder(null,"Stop",stop).build())
            .setOngoing(true).build();
        startForeground(11,n,ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE);
        cpu = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"wd:stream");
        wifi = getApplicationContext().getSystemService(WifiManager.class)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY,"wd:stream");
        cpu.acquire();
        wifi.acquire();
    }
    @Override public int onStartCommand(Intent intent,int flags,int startId) {
        if (intent != null && "stop".equals(intent.getAction())) stopSelf();
        return START_NOT_STICKY;
    }
    @Override public void onDestroy() {
        if (wifi != null && wifi.isHeld()) wifi.release();
        if (cpu != null && cpu.isHeld()) cpu.release();
        super.onDestroy();
    }
}
