import React, { useCallback, useState } from "react";
import { NavLink, Navigate, Route, Routes } from "react-router-dom";
import { ClerkLoaded, ClerkLoading, SignIn, SignedIn, SignedOut, useClerk, useUser } from "@clerk/clerk-react";
import {
  ChartLine,
  Coins,
  EnvelopeSimple,
  Graph,
  Moon,
  ShieldCheck,
  SignOut,
  Sun,
  UsersThree,
  Key,
  ClipboardText,
} from "@phosphor-icons/react";
import { ForbiddenContext } from "@/lib/api";
import { CARD, QUIET_BUTTON } from "@/components/ui";
import { CustomersPage } from "@/pages/CustomersPage";
import { PersonPage } from "@/pages/PersonPage";
import { ActivityPage } from "@/pages/ActivityPage";
import { EmailsPage } from "@/pages/EmailsPage";
import { FundingPage } from "@/pages/FundingPage";
import { OAuthAppsPage } from "@/pages/OAuthAppsPage";
import { MapPage } from "@/pages/MapPage";
import { SurveysPage } from "@/pages/SurveysPage";

const NAV = [
  { to: "/customers", label: "Customers", icon: UsersThree },
  { to: "/activity", label: "Activity", icon: ChartLine },
  { to: "/emails", label: "Emails", icon: EnvelopeSimple },
  { to: "/surveys", label: "Surveys", icon: ClipboardText },
  { to: "/funding", label: "Funding", icon: Coins },
  { to: "/oauth-apps", label: "OAuth apps", icon: Key },
  { to: "/map", label: "Dependency map", icon: Graph },
];

function ThemeButton() {
  const [theme, setTheme] = useState(() => document.documentElement.getAttribute("data-theme") || "dark");
  const next = theme === "dark" ? "light" : "dark";
  return (
    <button
      type="button"
      className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[12px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
      onClick={() => {
        document.documentElement.setAttribute("data-theme", next);
        try {
          window.localStorage.setItem("allternit-admin-theme", next);
        } catch {
          /* private mode: theme lasts for this page only */
        }
        setTheme(next);
      }}
    >
      {theme === "dark" ? <Sun size={14} aria-hidden /> : <Moon size={14} aria-hidden />}
      {theme === "dark" ? "Light mode" : "Dark mode"}
    </button>
  );
}

function AdminsOnly() {
  const { signOut } = useClerk();
  const { user } = useUser();
  return (
    <div className="clerk-page">
      <div className={`${CARD} w-full max-w-md space-y-3 bg-[var(--bg-secondary)] p-6 text-[13px]`}>
        <ShieldCheck size={32} aria-hidden className="text-[var(--text-secondary)]" />
        <h1 className="text-[20px] font-semibold">Admins only</h1>
        <p className="text-[var(--text-secondary)]">
          {user?.primaryEmailAddress?.emailAddress ?? "This account"} is not an Allternit admin. The cloud API refused
          it, so nothing here is shown.
        </p>
        <button type="button" className={QUIET_BUTTON} onClick={() => void signOut()}>
          <SignOut size={14} aria-hidden /> Sign out
        </button>
      </div>
    </div>
  );
}

function Shell() {
  const { signOut } = useClerk();
  const { user } = useUser();
  return (
    <div className="flex min-h-full text-[13px] text-[var(--text-primary)]">
      <aside className="sticky top-0 flex h-screen w-48 shrink-0 flex-col border-r border-[var(--border-subtle)] p-3">
        <div className="px-2 pb-3 text-[11px] uppercase tracking-[0.08em] text-[var(--text-tertiary)]">Allternit admin</div>
        <nav aria-label="Admin" className="space-y-1">
          {NAV.map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              className={({ isActive }) =>
                `flex items-center gap-2 rounded-md px-2 py-1.5 ${
                  isActive
                    ? "bg-[var(--bg-tertiary)] text-[var(--text-primary)]"
                    : "text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
                }`
              }
            >
              <Icon size={15} aria-hidden /> {label}
            </NavLink>
          ))}
        </nav>
        <div className="mt-auto space-y-1">
          <ThemeButton />
          <button
            type="button"
            onClick={() => void signOut()}
            className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[12px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]"
          >
            <SignOut size={14} aria-hidden /> Sign out
          </button>
          <div className="truncate px-2 pt-2 text-[11px] text-[var(--text-tertiary)]" title={user?.primaryEmailAddress?.emailAddress}>
            {user?.primaryEmailAddress?.emailAddress}
          </div>
          <div className="px-2 text-[11px] text-[var(--text-tertiary)]">Behind Cloudflare Access</div>
        </div>
      </aside>
      <main className="min-w-0 flex-1 p-5">
        <Routes>
          <Route path="/" element={<Navigate to="/customers" replace />} />
          <Route path="/customers" element={<CustomersPage />} />
          <Route path="/customers/:userId" element={<PersonPage />} />
          <Route path="/activity" element={<ActivityPage />} />
          <Route path="/emails" element={<EmailsPage />} />
          <Route path="/surveys" element={<SurveysPage />} />
          <Route path="/funding" element={<FundingPage />} />
          <Route path="/oauth-apps" element={<OAuthAppsPage />} />
          <Route path="/map" element={<MapPage />} />
          <Route path="*" element={<p className="text-[var(--text-secondary)]">No admin page here.</p>} />
        </Routes>
      </main>
    </div>
  );
}

export function App() {
  const [forbidden, setForbiddenState] = useState(false);
  const setForbidden = useCallback((value: boolean) => setForbiddenState(value), []);
  return (
    <>
      <ClerkLoading>
        <div className="clerk-page text-[13px] text-[var(--text-secondary)]" role="status">
          Loading…
        </div>
      </ClerkLoading>
      <ClerkLoaded>
        <SignedOut>
          <div className="clerk-page">
            <SignIn routing="hash" />
          </div>
        </SignedOut>
        <SignedIn>
          <ForbiddenContext.Provider value={setForbidden}>{forbidden ? <AdminsOnly /> : <Shell />}</ForbiddenContext.Provider>
        </SignedIn>
      </ClerkLoaded>
    </>
  );
}

/** Shown when the build had no VITE_CLERK_PUBLISHABLE_KEY. */
export function NotConfigured() {
  return (
    <div className="clerk-page">
      <div className={`${CARD} max-w-md space-y-2 bg-[var(--bg-secondary)] p-6 text-[13px]`}>
        <h1 className="text-[20px] font-semibold">Sign-in is not set up</h1>
        <p className="text-[var(--text-secondary)]">
          This build has no Clerk publishable key. Set VITE_CLERK_PUBLISHABLE_KEY on the allternit-admin Pages project
          and rebuild. The dependency map still works at <a className="underline" href="/map/">/map/</a>.
        </p>
      </div>
    </div>
  );
}
