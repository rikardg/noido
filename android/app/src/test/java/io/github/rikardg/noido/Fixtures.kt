package io.github.rikardg.noido

import android.graphics.Bitmap
import java.io.File
import java.nio.ByteBuffer

/** A document in the `fixtures/` folder of the repo. */
fun fixture(name: String) = File(System.getProperty("noido.fixtures"), name)

/**
 * Call this first in a test that draws on other threads. Robolectric sets
 * itself up at the first copy into a bitmap, and on another thread than the
 * main one the Java VM on Apple Silicon sometimes crashes in that.
 */
fun setUpBitmaps() = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
    .copyPixelsFromBuffer(ByteBuffer.allocateDirect(4))
