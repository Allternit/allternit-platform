"""Owner-consented MCP OAuth, using the SDK's PKCE and token endpoint handlers.

Client secrets are encrypted; authorization codes and bearer/refresh tokens are
stored by hash. A registration or an authorization request never grants access.
"""
import base64
import hashlib
import html
import secrets
import threading
from datetime import datetime, timedelta
from urllib.parse import urlparse

from cryptography.fernet import Fernet
from mcp.server.auth.provider import (AccessToken, AuthorizationCode, AuthorizationParams, RefreshToken,
    AuthorizeError, RegistrationError, TokenError, construct_redirect_uri)
from mcp.shared.auth import OAuthClientInformationFull, OAuthToken


def hashed(value):
    return hashlib.sha256(value.encode()).hexdigest()


class FreightOAuth:
    def __init__(self, cache, owner_token, issuer):
        parsed = urlparse(issuer)
        local = parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "localhost", "::1")
        remote = parsed.scheme == "https" and parsed.hostname and parsed.hostname not in ("127.0.0.1", "localhost", "::1")
        if not (local or remote) or parsed.username or parsed.password or parsed.query or parsed.fragment or parsed.path not in ("", "/"):
            raise ValueError("Freight issuer must be a loopback HTTP origin or an explicit HTTPS origin")
        self.cache, self.owner_token = cache, owner_token
        self.issuer = issuer.rstrip("/")
        self.resource = self.issuer + "/mcp/"
        self.cipher = Fernet(base64.urlsafe_b64encode(hashlib.sha256(owner_token.encode()).digest()))
        self._lock = threading.RLock()

    def now(self):
        return self.cache.clock()

    def save(self, kind, key, body, seconds):
        return self.cache.state_put("oauth_" + kind, hashed(key), dict(body, owner_fingerprint=hashed(self.owner_token)), 0,
                                    (self.now() + timedelta(seconds=seconds)).isoformat(), "oauth." + kind + "_created")

    def get(self, kind, key):
        record = self.cache.state_get("oauth_" + kind, hashed(key))
        return record if record and record.get("owner_fingerprint") == hashed(self.owner_token) else None

    def consume(self, kind, key):
        with self._lock, self.cache._mutex:
            record = self.get(kind, key)
            if record:
                self.cache.db.execute("DELETE FROM freight_state WHERE kind=? AND id=?", ("oauth_" + kind, hashed(key)))
            return record

    async def get_client(self, client_id):
        record = self.get("client", client_id)
        if not record:
            return None
        data = dict(record["client"])
        if data.get("client_secret"):
            data["client_secret"] = self.cipher.decrypt(data["client_secret"].encode()).decode()
        return OAuthClientInformationFull.model_validate(data)

    async def register_client(self, client_info):
        if len(self.cache.state_list("oauth_client")) >= 64:
            raise RegistrationError("invalid_client_metadata", "local client registration limit reached")
        if not client_info.redirect_uris or len(client_info.redirect_uris) > 8:
            raise RegistrationError("invalid_redirect_uri", "register one to eight owner-controlled callbacks")
        for uri in client_info.redirect_uris:
            parsed = urlparse(str(uri))
            local = parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "localhost", "::1")
            allternit = parsed.scheme == "https" and parsed.hostname in ("ai.allternit.com", "mcp.allternit.com", "platform.allternit.com")
            if not (local or allternit) or parsed.username or parsed.password or parsed.fragment:
                raise RegistrationError("invalid_redirect_uri", "callback must belong to this computer or an Allternit host")
        data = client_info.model_dump(mode="json")
        if data.get("client_secret"):
            data["client_secret"] = self.cipher.encrypt(data["client_secret"].encode()).decode()
        self.save("client", client_info.client_id, dict(client=data), 365 * 86400)

    async def authorize(self, client, params: AuthorizationParams):
        if params.resource and params.resource.rstrip("/") != self.resource.rstrip("/"):
            raise AuthorizeError("invalid_request", "resource must be this Freight MCP server")
        if set(params.scopes or []) - {"freight"}:
            raise AuthorizeError("invalid_scope", "only the Freight scope is supported")
        pending, csrf = secrets.token_urlsafe(32), secrets.token_urlsafe(32)
        self.save("pending", pending, dict(client_id=client.client_id, params=params.model_dump(mode="json"),
                    csrf_hash=hashed(csrf), csrf_encrypted=self.cipher.encrypt(csrf.encode()).decode()), 300)
        return self.issuer + "/connect/" + pending

    def consent_page(self, pending):
        record = self.get("pending", pending)
        if not record:
            raise KeyError("authorization request expired")
        csrf = self.cipher.decrypt(record["csrf_encrypted"].encode()).decode()
        callback = html.escape(record["params"]["redirect_uri"])
        return f'''<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Connect Allternit Freight</title>
<style>body{{font:16px/1.5 system-ui;background:#f5f7f8;color:#21332e;margin:10vh auto;max-width:560px;padding:24px}}form{{background:white;border:1px solid #dbe1de;border-radius:16px;padding:28px}}label,input,button{{display:block;box-sizing:border-box;width:100%;font:inherit;margin-top:16px;padding:12px}}button{{background:#246c59;color:white;border:0;border-radius:8px}}small{{overflow-wrap:anywhere}}</style>
<form method="post"><h1>Connect Allternit Freight</h1><p>Authorize this client to use your private Freight tools and app. Source permissions still apply. No broker contact or booking is enabled.</p><small>Callback: {callback}</small><input type="hidden" name="csrf" value="{html.escape(csrf)}"><label>Private local operator token<input type="password" name="operator_token" autocomplete="off" required></label><button name="decision" value="allow">Connect this client</button><button name="decision" value="deny">Cancel</button></form></html>'''

    def consent(self, pending, csrf, owner_token, decision):
        with self._lock:
            record = self.get("pending", pending)
            if not record or not secrets.compare_digest(record["csrf_hash"], hashed(csrf)):
                raise PermissionError("authorization request expired or invalid")
            params = AuthorizationParams.model_validate(record["params"])
            if decision == "deny":
                self.consume("pending", pending)
                return construct_redirect_uri(str(params.redirect_uri), error="access_denied", state=params.state)
            if decision != "allow" or not secrets.compare_digest(owner_token, self.owner_token):
                raise PermissionError("private operator authorization required")
            self.consume("pending", pending)
            code = secrets.token_urlsafe(32)
            value = AuthorizationCode(code="", client_id=record["client_id"], scopes=params.scopes or ["freight"],
                expires_at=(self.now() + timedelta(seconds=120)).timestamp(), code_challenge=params.code_challenge,
                redirect_uri=params.redirect_uri, redirect_uri_provided_explicitly=params.redirect_uri_provided_explicitly,
                resource=self.resource, subject="local-carrier-owner")
            self.save("code", code, dict(value=value.model_dump(mode="json")), 120)
            return construct_redirect_uri(str(params.redirect_uri), code=code, state=params.state)

    async def load_authorization_code(self, client, authorization_code):
        record = self.get("code", authorization_code)
        if not record or record["value"]["client_id"] != client.client_id:
            return None
        return AuthorizationCode.model_validate(dict(record["value"], code=authorization_code))

    async def exchange_authorization_code(self, client, authorization_code):
        if not self.consume("code", authorization_code.code):
            raise TokenError("invalid_grant", "authorization code already used or expired")
        return self.issue(client.client_id, authorization_code.scopes)

    def issue(self, client_id, scopes):
        access, refresh, grant = secrets.token_urlsafe(40), secrets.token_urlsafe(40), secrets.token_hex(16)
        expiry = int((self.now() + timedelta(hours=1)).timestamp())
        self.save("access", access, dict(client_id=client_id, scopes=scopes, resource=self.resource, grant=grant, expires_at=expiry), 3600)
        self.save("refresh", refresh, dict(client_id=client_id, scopes=scopes, resource=self.resource, grant=grant), 30 * 86400)
        return OAuthToken(access_token=access, token_type="Bearer", expires_in=3600, refresh_token=refresh, scope=" ".join(scopes))

    async def load_access_token(self, token):
        if secrets.compare_digest(token, self.owner_token):
            return AccessToken(token=token, client_id="local-operator", scopes=["freight"], resource=self.resource, subject="local-carrier-owner")
        record = self.get("access", token)
        if not record:
            return None
        if self.get("revoked", record["grant"]):
            return None
        return AccessToken(token=token, client_id=record["client_id"], scopes=record["scopes"], resource=self.resource,
                           expires_at=record.get("expires_at"),
                           subject="local-carrier-owner")

    async def load_refresh_token(self, client, refresh_token):
        record = self.get("refresh", refresh_token)
        if not record or record["client_id"] != client.client_id or self.get("revoked", record["grant"]):
            return None
        return RefreshToken(token=refresh_token, client_id=client.client_id, scopes=record["scopes"], resource=self.resource, subject="local-carrier-owner")

    async def exchange_refresh_token(self, client, refresh_token, scopes):
        record = self.consume("refresh", refresh_token.token)
        if not record or record["client_id"] != client.client_id or set(scopes) - set(record["scopes"]):
            raise TokenError("invalid_grant", "refresh grant expired, reused or outside its scope")
        self.save("revoked", record["grant"], dict(revoked=True), 30 * 86400)
        return self.issue(client.client_id, scopes)

    async def revoke_token(self, token):
        record = self.get("access", token.token) or self.get("refresh", token.token)
        if record and not self.get("revoked", record["grant"]):
            self.save("revoked", record["grant"], dict(revoked=True), 30 * 86400)
