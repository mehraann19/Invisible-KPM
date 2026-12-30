package com.invisiblex.overlay

import android.app.Service
import android.content.Intent
import android.graphics.Color
import android.graphics.PixelFormat
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.view.Gravity
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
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
    private external fun nativeGetMenuBounds(out: IntArray)

    private lateinit var wm: WindowManager
    private lateinit var surfaceView: SurfaceView
    private lateinit var surfaceParams: WindowManager.LayoutParams
    private lateinit var touchView: View
    private lateinit var touchParams: WindowManager.LayoutParams
    private val handler = Handler(Looper.getMainLooper())
    private val bounds = IntArray(4)
    private var lastOpen = false
    private var lastX = -1
    private var lastY = -1
    private var lastW = -1
    private var lastH = -1

    private val syncRunnable = object : Runnable {
        override fun run() {
            if (nativeShouldExit()) {
                stopSelf()
                return
            }
            val open = nativeIsMenuOpen()
            if (open != lastOpen) {
                lastOpen = open
                touchView.visibility = if (open) View.VISIBLE else View.GONE
            }
            if (open) {
                nativeGetMenuBounds(bounds)
                val x = bounds[0]
                val y = bounds[1]
                val w = bounds[2].coerceAtLeast(100)
                val h = bounds[3].coerceAtLeast(100)
                if (x != lastX || y != lastY || w != lastW || h != lastH) {
                    lastX = x
                    lastY = y
                    lastW = w
                    lastH = h
                    touchParams.x = x
                    touchParams.y = y
                    touchParams.width = w
                    touchParams.height = h
                    wm.updateViewLayout(touchView, touchParams)
                }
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

        touchView = View(this).apply {
            setBackgroundColor(Color.TRANSPARENT)
            visibility = View.GONE
            setOnTouchListener { _, ev ->
                val sx = ev.x + touchParams.x
                val sy = ev.y + touchParams.y
                nativeOnTouch(ev.actionMasked, sx, sy)
                true
            }
        }

        touchParams = WindowManager.LayoutParams(
            500,
            380,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = 40
            y = 120
        }

        wm.addView(surfaceView, surfaceParams)
        wm.addView(touchView, touchParams)
        handler.post(syncRunnable)
    }

    override fun onDestroy() {
        handler.removeCallbacks(syncRunnable)
        if (::touchView.isInitialized) {
            runCatching { wm.removeView(touchView) }
        }
        if (::surfaceView.isInitialized) {
            runCatching { wm.removeView(surfaceView) }
        }
        super.onDestroy()
    }
}
