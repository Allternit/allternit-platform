package com.allternit.core.files

import android.content.Context

/** A device-only, single-widget credential. No Clerk session crosses this boundary. */
object AppWidgetSecret {
    private fun file(context: Context) = SealedSecret(context, "account-widget", KeystoreBox("account-widget", "app-widget-v1"))
    @Synchronized fun read(context: Context) = file(context).read()
    @Synchronized fun write(context: Context, grant: String?) = file(context).write(grant)
}
