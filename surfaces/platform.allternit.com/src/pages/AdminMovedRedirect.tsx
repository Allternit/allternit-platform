import { useEffect } from "react";
import { useLocation } from "react-router-dom";

const ADMIN_ORIGIN = "https://admin.allternit.com";
const MOVED = ["customers", "funding", "oauth-apps"];

/** Company staff pages live on admin.allternit.com; send old links there. */
export function AdminMovedRedirect() {
  const { pathname, search } = useLocation();
  useEffect(() => {
    const sub = pathname.replace(/^\/admin\/?/, "").split("/")[0];
    const rest = MOVED.includes(sub) ? pathname.replace(/^\/admin/, "") : "/";
    window.location.replace(`${ADMIN_ORIGIN}${rest}${MOVED.includes(sub) ? search : ""}`);
  }, [pathname, search]);
  return <p style={{ padding: 24 }}>Moved to the company admin</p>;
}
