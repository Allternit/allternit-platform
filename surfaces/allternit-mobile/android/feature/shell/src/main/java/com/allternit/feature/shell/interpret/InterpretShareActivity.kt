package com.allternit.feature.shell.interpret

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/** A distinct native share target keeps existing Share to a bot behavior intact. */
class InterpretShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val forwarded = Intent(intent).setClassName(packageName, "com.allternit.feature.shell.MainActivity")
            .putExtra("interpret", true).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        startActivity(forwarded)
        finish()
    }
}
