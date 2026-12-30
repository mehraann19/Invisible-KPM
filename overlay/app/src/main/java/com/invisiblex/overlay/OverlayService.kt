package com.invisiblex.overlay

import android.app.Service
import android.content.Intent
import android.graphics.Color
import android.graphics.PixelFormat
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.view.Gravity
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowManager
import android.widget.Button
import kotlin.math.abs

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
    private external fun nativeSetMenuOpen(open: Boolean)
    private external fun nativeIsMenuOpen(): Boolean
    private external fun nativeShouldExit(): Boolean

    private lateinit var wm: WindowManager
    private lateinit var surfaceView: SurfaceView
    private lateinit var surfaceParams: WindowManager.LayoutParams
    private lateinit var toggleBtn: Button
    private lateinit var toggleParams: WindowManager.LayoutParams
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
                if (open) {
                    surfaceParams.flags = surfaceParams.flags and WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE.inv()
                } else {
                    surfaceParams.flags = surfaceParams.flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                }
                wm.updateViewLayout(surfaceView, surfaceParams)
            }
            handler.postDelayed(this, 80)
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
                nativeOnTouch(ev.actionMasked, ev.rawX, ev.rawY)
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
        }

        toggleBtn = Button(this).apply {
            text = "IX"
            textSize = 12f
            setTextColor(Color.WHITE)
            setBackgroundColor(Color.argb(200, 24, 24, 28))
            setPadding(0, 0, 0, 0)
        }

        val sizePx = (44 * resources.displayMetrics.density).toInt()
        toggleParams = WindowManager.LayoutParams(
            sizePx,
            sizePx,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = 40
            y = 180
        }

        var downX = 0f
        var downY = 0f
        var startX = 0
        var startY = 0
        var moved = false
        toggleBtn.setOnTouchListener { _, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = ev.rawX
                    downY = ev.rawY
                    startX = toggleParams.x
                    startY = toggleParams.y
                    moved = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (ev.rawX - downX).toInt()
                    val dy = (ev.rawY - downY).toInt()
                    if (abs(dx) > 8 || abs(dy) > 8) {
                        moved = true
                    }
                    toggleParams.x = startX + dx
                    toggleParams.y = startY + dy
                    wm.updateViewLayout(toggleBtn, toggleParams)
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (!moved) {
                        val next = !nativeIsMenuOpen()
                        nativeSetMenuOpen(next)
                    }
                    true
                }
                else -> false
            }
        }

        wm.addView(surfaceView, surfaceParams)
        wm.addView(toggleBtn, toggleParams)
        nativeSetMenuOpen(true)
        handler.post(syncRunnable)
    }

    override fun onDestroy() {
        handler.removeCallbacks(syncRunnable)
        if (::surfaceView.isInitialized) {
            runCatching { wm.removeView(surfaceView) }
        }
        if (::toggleBtn.isInitialized) {
            runCatching { wm.removeView(toggleBtn) }
        }
        super.onDestroy()
    }
}
