#!/usr/bin/env bash
# Add to an entitlements file what a provisioning profile grants Dragent.
#
#   profile-entitlements.sh <profile.plist> <base.entitlements> <out> <bundle id>
#
# <profile.plist> is the decoded profile (`security cms -D -i <profile>`).
# macOS kills an app at launch when it claims one of these and its profile
# doesn't grant it, so only granted ones are ever added. Prints what it added.
set -euo pipefail

PROFILE="$1" BASE="$2" OUT="$3" BUNDLE_ID="$4"
BUDDY=/usr/libexec/PlistBuddy
PASSKEYS="com.apple.developer.web-browser.public-key-credential"

granted() { "$BUDDY" -c "Print :Entitlements:$1" "$PROFILE" 2>/dev/null || true; }

TEAM="$(granted com.apple.developer.team-identifier)"
APP_ID="$(granted com.apple.application-identifier)"
if [[ -z "$TEAM" || -z "$APP_ID" ]]; then
  echo "The provisioning profile names no team or app." >&2
  exit 1
fi
if [[ "$APP_ID" != "$TEAM.$BUNDLE_ID" && "$APP_ID" != "$TEAM.*" ]]; then
  echo "The provisioning profile is for $APP_ID, not $TEAM.$BUNDLE_ID." >&2
  exit 1
fi
EXPIRES="$("$BUDDY" -c "Print :ExpirationDate" "$PROFILE" 2>/dev/null || true)"
if [[ -n "$EXPIRES" ]]; then
  # "Tue Dec 22 08:00:00 WAT 2026": the zone's name isn't portable, drop it.
  STAMP="$(awk '{print $2, $3, $4, $NF}' <<<"$EXPIRES")"
  UNTIL="$(LC_ALL=C date -j -f "%b %d %T %Y" "$STAMP" +%s 2>/dev/null || echo "")"
  if [[ -n "$UNTIL" && "$UNTIL" -lt "$(date +%s)" ]]; then
    echo "The provisioning profile expired on $EXPIRES." >&2
    exit 1
  fi
fi

cp "$BASE" "$OUT"
"$BUDDY" -c "Add :com.apple.application-identifier string $TEAM.$BUNDLE_ID" "$OUT"
"$BUDDY" -c "Add :com.apple.developer.team-identifier string $TEAM" "$OUT"
if [[ "$(granted "$PASSKEYS")" == "true" ]]; then
  "$BUDDY" -c "Add :$PASSKEYS bool true" "$OUT"
  echo "$PASSKEYS"
fi
