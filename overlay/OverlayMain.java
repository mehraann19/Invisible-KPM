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
import android.widget.CompoundButton;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.InputStreamReader;

public class OverlayMain {
    private static LinearLayout panel;
    private static Handler mainHandler;

    public static void main(String[] args) throws Exception {
        if (Looper.myLooper() == null) {
            Looper.prepareMainLooper();
        }
        mainHandler = new Handler(Looper.getMainLooper());

        Class<?> atCls = Class.forName("android.app.ActivityThread");
        Object at = atCls.getMethod("systemMain").invoke(null);
        Context ctx = (Context) atCls.getMethod("getSystemContext").invoke(at);
        WindowManager wm = (WindowManager) ctx.getSystemService(Context.WINDOW_SERVICE);

        panel = new LinearLayout(ctx);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setPadding(28, 22, 28, 22);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xE6141720);
        bg.setCornerRadius(24f);
        bg.setStroke(2, 0xFF3A4154);
        panel.setBackground(bg);
        panel.setVisibility(View.GONE);

        TextView title = new TextView(ctx);
        title.setText("INVISIBLEX");
        title.setTextColor(0xFFFF5252);
        title.setTextSize(15f);
        title.setPadding(0, 0, 0, 14);
        panel.addView(title);

        final WindowManager.LayoutParams lp = new WindowManager.LayoutParams(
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
                        wm.updateViewLayout(panel, lp);
                        return true;
                }
                return false;
            }
        });

        addToggle(ctx, "Fast Gun Switch", "switch");
        addToggle(ctx, "Fast Reload", "reload");
        addToggle(ctx, "Aim Always Goes To Head", "head");

        wm.addView(panel, lp);

        Thread reader = new Thread(() -> {
            try (BufferedReader br = new BufferedReader(new InputStreamReader(System.in))) {
                String line;
                while ((line = br.readLine()) != null) {
                    final String cmd = line.trim();
                    if ("show".equals(cmd)) {
                        mainHandler.post(() -> panel.setVisibility(View.VISIBLE));
                    } else if ("hide".equals(cmd)) {
                        mainHandler.post(() -> panel.setVisibility(View.GONE));
                    } else if ("quit".equals(cmd)) {
                        mainHandler.post(() -> {
                            try { wm.removeView(panel); } catch (Throwable ignored) {}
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

        Switch sw = new Switch(ctx);
        sw.setChecked(true);
        sw.setOnCheckedChangeListener(new CompoundButton.OnCheckedChangeListener() {
            @Override
            public void onCheckedChanged(CompoundButton buttonView, boolean isChecked) {
                System.out.println("toggle " + key + " " + (isChecked ? "1" : "0"));
                System.out.flush();
            }
        });
        row.addView(sw);
        panel.addView(row);
    }
}
