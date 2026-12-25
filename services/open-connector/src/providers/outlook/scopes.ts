export const outlookProviderScopes = {
  userRead: "User.Read",
  mailReadWrite: "Mail.ReadWrite",
  mailSend: "Mail.Send",
  mailboxSettingsReadWrite: "MailboxSettings.ReadWrite",
  mailRead: "Mail.Read",
  mailReadBasic: "Mail.ReadBasic",
  mailboxSettingsRead: "MailboxSettings.Read",
  calendarsReadWrite: "Calendars.ReadWrite",
  offlineAccess: "offline_access",
} as const;

export const outlookReadScopes: string[] = [outlookProviderScopes.userRead, outlookProviderScopes.mailReadWrite];
export const outlookWriteScopes: string[] = [outlookProviderScopes.mailReadWrite];
export const outlookSendScopes: string[] = [outlookProviderScopes.mailSend];
export const outlookSettingsReadScopes: string[] = [outlookProviderScopes.mailboxSettingsReadWrite];
export const outlookSettingsWriteScopes: string[] = [outlookProviderScopes.mailboxSettingsReadWrite];
export const outlookCalendarScopes: string[] = [outlookProviderScopes.calendarsReadWrite];
/**
 * Requested on every new sign-in. Connections made before `Calendars.ReadWrite` was added keep the
 * permissions they were granted (a token refresh sends no scope), so only their calendar calls fail.
 */
export const outlookOAuthScopes: string[] = [
  outlookProviderScopes.userRead,
  outlookProviderScopes.mailReadWrite,
  outlookProviderScopes.mailSend,
  outlookProviderScopes.mailboxSettingsReadWrite,
  outlookProviderScopes.calendarsReadWrite,
  outlookProviderScopes.offlineAccess,
];
