import React from "react";
import { ArrowSquareOut } from "@phosphor-icons/react";
import { PageHeader, QUIET_BUTTON } from "@/components/ui";

// The dependency map is built into /map/ by scripts/build-admin-site.sh and served behind the
// same Access guard. Same origin, so the frame is allowed (X-Frame-Options SAMEORIGIN).
export function MapPage() {
  return (
    <div className="flex h-[calc(100vh-40px)] flex-col gap-4">
      <PageHeader title="Dependency map" subtitle="Products, features, journeys and the code under them.">
        <a className={QUIET_BUTTON} href="/map/" target="_blank" rel="noopener">
          <ArrowSquareOut size={14} aria-hidden /> Open full page
        </a>
      </PageHeader>
      <iframe
        title="Dependency map"
        src="/map/"
        className="min-h-0 w-full flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-secondary)]"
      />
    </div>
  );
}
