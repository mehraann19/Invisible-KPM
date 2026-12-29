import android.content.Context;
import android.graphics.Color;
import android.graphics.PixelFormat;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.InputStreamReader;

public class OverlayMain {
    private static LinearLayout panel;
    private static WindowManager wm;
    private static WindowManager.LayoutParams lp;
    private static Handler mainHandler;
    private static boolean attached = false;

    public static void main(String[] args) throws Exception {
        if (Looper.myLooper() == null) {
            Looper.prepareMainLooper();
        }
        mainHandler = new Handler(Looper.getMainLooper());

        Class<?> atCls = Class.forName("android.app.ActivityThread");
        Object at = atCls.getMethod("systemMain").invoke(null);
        Context ctx = (Context) atCls.getMethod("getSystemContext").invoke(at);
        wm = (WindowManager) ctx.getSystemService(Context.WINDOW_SERVICE);

        panel = new LinearLayout(ctx);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setPadding(28, 22, 28, 22);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xE6141720);
        bg.setCornerRadius(24f);
        bg.setStroke(2, 0xFF3A4154);
        panel.setBackground(bg);

        TextView title = new TextView(ctx);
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
        lp.packageName = "com.android.shell";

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

        addToggle(ctx, "Fast Gun Switch", "switch");
        addToggle(ctx, "Fast Reload", "reload");
        addToggle(ctx, "Aim Always Goes To Head", "head");
        addToggle(ctx, "No Recoil", "recoil");

        Thread reader = new Thread(() -> {
            try (BufferedReader br = new BufferedReader(new InputStreamReader(System.in))) {
                String line;
                while ((line = br.readLine()) != null) {
                    final String cmd = line.trim();
                    if ("show".equals(cmd)) {
                        mainHandler.post(() -> {
                            if (!attached) {
                                try {
                                    wm.addView(panel, lp);
                                    attached = true;
                                } catch (Throwable t) {
                                    t.printStackTrace(System.err);
                                }
                            }
                        });
                    } else if ("hide".equals(cmd)) {
                        mainHandler.post(() -> {
                            if (attached) {
                                try {
                                    wm.removeView(panel);
                                } catch (Throwable t) {
                                    t.printStackTrace(System.err);
                                }
                                attached = false;
                            }
                        });
                    } else if ("quit".equals(cmd)) {
                        mainHandler.post(() -> {
                            if (attached) {
                                try { wm.removeView(panel); } catch (Throwable ignored) {}
                                attached = false;
                            }
                            Looper.myLooper().quitSafely();
                        });
                        break;
                    }
                }
            } catch (Throwable ignored) {}
        });
        reader.setDaemon(true);
        reader.start();

        Looper.loop();
    }

    private static void addToggle(Context ctx, String label, final String key) {
        LinearLayout row = new LinearLayout(ctx);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(0, 10, 0, 10);

        TextView tv = new TextView(ctx);
        tv.setText(label);
        tv.setTextColor(Color.WHITE);
        tv.setTextSize(13f);
        tv.setPadding(0, 0, 28, 0);
        LinearLayout.LayoutParams tvLp = new LinearLayout.LayoutParams(
                0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        row.addView(tv, tvLp);

        final boolean[] state = new boolean[]{true};
        final TextView btn = new TextView(ctx);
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
                System.out.println("toggle " + key + " " + (state[0] ? "1" : "0"));
                System.out.flush();
            }
        });
        row.addView(btn);
        panel.addView(row);
    }
}
