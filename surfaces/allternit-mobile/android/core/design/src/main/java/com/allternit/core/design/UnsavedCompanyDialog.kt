package com.allternit.core.design

import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable

/** Asked before a sign-out that would delete company changes the account does not have (iOS `unsavedCompanyAlert`). */
@Composable
fun UnsavedCompanyDialog(onStay: () -> Unit, onLeave: () -> Unit) {
    AlertDialog(
        onDismissRequest = onStay,
        title = { Text("Some changes aren’t saved") },
        text = { Text("Your company in Office has changes that could not be saved to your account. Logging out deletes them from this phone.") },
        confirmButton = { TextButton(onClick = onLeave) { Text("Log out anyway", color = AllternitStatic.StatusError) } },
        dismissButton = { TextButton(onClick = onStay) { Text("Stay logged in") } },
    )
}
