---
description: Digest of recent activity across connected apps (daily, weekly or since a date)
argument-hint: "[daily | weekly | since <date>]"
---

Build an activity digest from the user's connected apps for this window: $ARGUMENTS

Default to the last 24 hours when no window is given. Use the source-management skill to list which apps are connected, then the search-strategy skill to pull recent activity from each, and the knowledge-synthesis skill to write the result. Group by topic, put action items and decisions first, and cite the app, item and date for each line. Say which apps were searched and which were not connected. Leave private direct messages out of the digest unless the user asks for them.
