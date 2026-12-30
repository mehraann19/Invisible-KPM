package com.invisiblex.overlay

import android.app.Service
import android.content.Intent
import android.graphics.PixelFormat
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowManager

class OverlayService : Service() {
    companion object {
        init {
            System.loadLibrary("invisiblex_overlay")
        }
    }

    private external fun nativeSurfaceCreated(surface: Surface, width: Int, height: Int)
    private external fun nativeSurfaceChanged(width: Int, height: Int)
    private external fun nativeSurfaceDestroyed()
    private external fun nativeOnTouch(action: Int, x: Float, y: Float)
    private external fun nativeIsMenuOpen(): Boolean
    private external fun nativeShouldExit(): Boolean

    private lateinit var wm: WindowManager
    private lateinit var surfaceView: SurfaceView
    private lateinit var surfaceParams: WindowManager.LayoutParams
    private val handler = Handler(Looper.getMainLooper())
    private var lastMenuOpen = false

    private val syncRunnable = object : Runnable {
        override fun run() {
            if (nativeShouldExit()) {
                stopSelf()
                return
            }
            val open = nativeIsMenuOpen()
            if (open != lastMenuOpen) {
                lastMenuOpen = open
                Log.i("InvisibleX", "menu_open=$open")
                if (open) {
                    surfaceParams.flags = surfaceParams.flags and WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE.inv()
                    surfaceParams.alpha = 1.0f
                } else {
                    surfaceParams.flags = surfaceParams.flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                    surfaceParams.alpha = 0.78f
                }
                wm.updateViewLayout(surfaceView, surfaceParams)
            }
            handler.postDelayed(this, 50)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        wm = getSystemService(WINDOW_SERVICE) as WindowManager

        surfaceView = SurfaceView(this).apply {
            setZOrderOnTop(true)
            holder.setFormat(PixelFormat.TRANSLUCENT)
            holder.addCallback(object : SurfaceHolder.Callback {
                override fun surfaceCreated(holder: SurfaceHolder) {
                    nativeSurfaceCreated(holder.surface, width, height)
                }

                override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                    nativeSurfaceChanged(width, height)
                }

                override fun surfaceDestroyed(holder: SurfaceHolder) {
                    nativeSurfaceDestroyed()
                }
            })
            setOnTouchListener { _, ev ->
                nativeOnTouch(ev.actionMasked, ev.x, ev.y)
                true
            }
        }

        surfaceParams = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            alpha = 0.78f
        }

        wm.addView(surfaceView, surfaceParams)
        handler.post(syncRunnable)
    }

    override fun onDestroy() {
        handler.removeCallbacks(syncRunnable)
        if (::surfaceView.isInitialized) {
            runCatching { wm.removeView(surfaceView) }
        }
        super.onDestroy()
    }
}
