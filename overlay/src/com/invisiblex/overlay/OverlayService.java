package com.invisiblex.overlay;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.PixelFormat;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.PrintWriter;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;

public class OverlayService extends Service {
    private static final int PORT = 47391;
    private WindowManager wm;
    private WindowManager.LayoutParams lp;
    private LinearLayout panel;
    private Handler mainHandler;
    private boolean attached = false;
    private volatile PrintWriter clientOut;
    private ServerSocket serverSocket;

    @Override
    public void onCreate() {
        super.onCreate();
        startForegroundNotification();
        mainHandler = new Handler(Looper.getMainLooper());
        wm = (WindowManager) getSystemService(WINDOW_SERVICE);
        buildPanel();
        startServer();
    }

    private void startForegroundNotification() {
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel ch = new NotificationChannel(
                    "ivx", "InvisibleX", NotificationManager.IMPORTANCE_MIN);
            NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
            if (nm != null) {
                nm.createNotificationChannel(ch);
            }
            Notification n = new Notification.Builder(this, "ivx")
                    .setContentTitle("InvisibleX")
                    .setContentText("Volume Up to toggle menu")
                    .setSmallIcon(android.R.drawable.ic_menu_manage)
                    .build();
            startForeground(1, n);
        }
    }

    private void buildPanel() {
        panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setPadding(28, 22, 28, 22);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xE6141720);
        bg.setCornerRadius(24f);
        bg.setStroke(2, 0xFF3A4154);
        panel.setBackground(bg);

        TextView title = new TextView(this);
        title.setText("INVISIBLEX");
        title.setTextColor(0xFFFF5252);
        title.setTextSize(15f);
        title.setPadding(0, 0, 0, 14);
        panel.addView(title);

        lp = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                PixelFormat.TRANSLUCENT
        );
        lp.gravity = Gravity.TOP | Gravity.START;
        lp.x = 40;
        lp.y = 140;

        title.setOnTouchListener(new View.OnTouchListener() {
            private int initX, initY;
            private float touchX, touchY;
            @Override
            public boolean onTouch(View v, MotionEvent ev) {
                switch (ev.getAction()) {
                    case MotionEvent.ACTION_DOWN:
                        initX = lp.x;
                        initY = lp.y;
                        touchX = ev.getRawX();
                        touchY = ev.getRawY();
                        return true;
                    case MotionEvent.ACTION_MOVE:
                        lp.x = initX + (int) (ev.getRawX() - touchX);
                        lp.y = initY + (int) (ev.getRawY() - touchY);
                        if (attached) {
                            wm.updateViewLayout(panel, lp);
                        }
                        return true;
                }
                return false;
            }
        });

        addToggle("Fast Gun Switch", "switch");
        addToggle("Fast Reload", "reload");
        addToggle("Aim Always Goes To Head", "head");
        addToggle("No Recoil", "recoil");
    }

    private void addToggle(String label, final String key) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(0, 10, 0, 10);

        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextColor(Color.WHITE);
        tv.setTextSize(13f);
        tv.setPadding(0, 0, 28, 0);
        row.addView(tv, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));

        final boolean[] state = new boolean[]{true};
        final TextView btn = new TextView(this);
        btn.setText("ON");
        btn.setTextColor(Color.WHITE);
        btn.setTextSize(12f);
        btn.setPadding(24, 10, 24, 10);
        final GradientDrawable pill = new GradientDrawable();
        pill.setCornerRadius(16f);
        pill.setColor(0xFF2E7D32);
        btn.setBackground(pill);
        btn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                state[0] = !state[0];
                btn.setText(state[0] ? "ON" : "OFF");
                pill.setColor(state[0] ? 0xFF2E7D32 : 0xFF454B5E);
                PrintWriter out = clientOut;
                if (out != null) {
                    new Thread(() -> {
                        try {
                            out.println("toggle " + key + " " + (state[0] ? "1" : "0"));
                            out.flush();
                        } catch (Throwable ignored) {}
                    }).start();
                }
            }
        });
        row.addView(btn);
        panel.addView(row);
    }

    private void startServer() {
        Thread t = new Thread(() -> {
            try {
                serverSocket = new ServerSocket(PORT, 4, InetAddress.getByName("127.0.0.1"));
                while (!serverSocket.isClosed()) {
                    Socket s = serverSocket.accept();
                    clientOut = new PrintWriter(s.getOutputStream(), true);
                    BufferedReader br = new BufferedReader(new InputStreamReader(s.getInputStream()));
                    String line;
                    while ((line = br.readLine()) != null) {
                        final String cmd = line.trim();
                        if ("show".equals(cmd)) {
                            mainHandler.post(() -> {
                                if (!attached) {
                                    try {
                                        wm.addView(panel, lp);
                                        attached = true;
                                    } catch (Throwable err) {
                                        err.printStackTrace();
                                    }
                                }
                            });
                        } else if ("hide".equals(cmd)) {
                            mainHandler.post(() -> {
                                if (attached) {
                                    try { wm.removeView(panel); } catch (Throwable ignored) {}
                                    attached = false;
                                }
                            });
                        } else if ("quit".equals(cmd)) {
                            mainHandler.post(() -> {
                                if (attached) {
                                    try { wm.removeView(panel); } catch (Throwable ignored) {}
                                    attached = false;
                                }
                                stopSelf();
                            });
                            break;
                        }
                    }
                    s.close();
                }
            } catch (Throwable err) {
                err.printStackTrace();
            }
        });
        t.setDaemon(true);
        t.start();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        super.onDestroy();
        try { if (serverSocket != null) serverSocket.close(); } catch (Throwable ignored) {}
        if (attached) {
            try { wm.removeView(panel); } catch (Throwable ignored) {}
            attached = false;
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
