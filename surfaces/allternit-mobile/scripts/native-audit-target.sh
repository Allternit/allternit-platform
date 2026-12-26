# Sourced by both Maestro runners. Never run a native audit against the Play web wrapper.
select_native_android() {
  AND_SERIAL="${ANDROID_SERIAL:-$(adb devices | awk 'NR>1 && $2=="device"{print $1}')}"
  if [ -z "$AND_SERIAL" ] || [[ "$AND_SERIAL" == *$'\n'* ]]; then
    echo "Choose one connected Android test target with ANDROID_SERIAL." >&2
    return 1
  fi
  local candidate activities
  for candidate in "${AUDIT_ANDROID_ID:-com.allternit.app.ondevice}" "${AUDIT_ANDROID_ID:-com.allternit.app}"; do
    activities="$(adb -s "$AND_SERIAL" shell cmd package query-activities --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -p "$candidate")" || continue
    if [[ "$activities" == *"$candidate/com.allternit.feature.shell.MainActivity"* ]]; then
      AND_APP="$candidate"
      return 0
    fi
  done
  echo "No native Allternit launcher on $AND_SERIAL." >&2
  return 1
}
