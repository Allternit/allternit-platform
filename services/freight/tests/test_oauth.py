import base64
import hashlib
import re
import tempfile
import unittest
from pathlib import Path
from urllib.parse import parse_qs, urlparse

from fastapi.testclient import TestClient
from freight.api import create_app
from freight.cache import Cache


class OAuthAcceptance(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.path = Path(self.directory.name) / "freight.sqlite"
        self.cache = Cache(self.path, [])
        self.owner = "private-test-operator-" + "x" * 40
        self.base = "http://127.0.0.1:8768"
        self.context = TestClient(create_app(self.cache, self.owner, issuer_url=self.base), base_url=self.base, follow_redirects=False)
        self.client = self.context.__enter__()
        self.callback = "http://127.0.0.1:8013/mcp/oauth/callback"

    def tearDown(self):
        self.context.__exit__(None, None, None)
        self.cache.close()
        self.directory.cleanup()

    def register(self):
        response = self.client.post("/register", json=dict(client_name="Allternit", redirect_uris=[self.callback],
            token_endpoint_auth_method="none", grant_types=["authorization_code", "refresh_token"], response_types=["code"]))
        self.assertEqual(response.status_code, 201, response.text)
        return response.json()["client_id"]

    def grant(self):
        client_id = self.register()
        verifier = "a" * 64
        challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
        response = self.client.get("/authorize", params=dict(client_id=client_id, redirect_uri=self.callback,
            response_type="code", code_challenge=challenge, code_challenge_method="S256", scope="freight",
            resource=self.base + "/mcp/", state="test-state"))
        self.assertEqual(response.status_code, 302, response.text)
        consent_url = response.headers["location"]
        page = self.client.get(consent_url)
        csrf = re.search(r'name="csrf" value="([^"]+)"', page.text).group(1)
        # Registration and GET authorization do not themselves grant a token.
        self.assertEqual(self.cache.state_list("oauth_access"), [])
        consent = self.client.post(consent_url, data=dict(csrf=csrf, operator_token=self.owner, decision="allow"))
        self.assertEqual(consent.status_code, 303, consent.text)
        query = parse_qs(urlparse(consent.headers["location"]).query)
        self.assertEqual(query["state"], ["test-state"])
        return client_id, query["code"][0], verifier

    def exchange(self, client_id, code, verifier):
        return self.client.post("/token", data=dict(grant_type="authorization_code", client_id=client_id,
            code=code, code_verifier=verifier, redirect_uri=self.callback, resource=self.base + "/mcp/"))

    def test_real_pkce_consent_exchange_mcp_and_refresh_rotation(self):
        client_id, code, verifier = self.grant()
        response = self.exchange(client_id, code, verifier)
        self.assertEqual(response.status_code, 200, response.text)
        tokens = response.json()
        self.assertEqual(self.exchange(client_id, code, verifier).status_code, 400)
        result = self.client.post("/mcp/", headers={"Authorization": "Bearer " + tokens["access_token"], "Accept": "application/json, text/event-stream"},
            json=dict(jsonrpc="2.0", id=1, method="tools/list", params={}))
        self.assertEqual(result.status_code, 200, result.text[:200])
        self.assertIn("freight_open", {tool["name"] for tool in result.json()["result"]["tools"]})
        refreshed = self.client.post("/token", data=dict(grant_type="refresh_token", client_id=client_id,
            refresh_token=tokens["refresh_token"], scope="freight"))
        self.assertEqual(refreshed.status_code, 200, refreshed.text)
        self.assertNotEqual(refreshed.json()["access_token"], tokens["access_token"])
        self.assertEqual(self.client.post("/token", data=dict(grant_type="refresh_token", client_id=client_id,
            refresh_token=tokens["refresh_token"])).status_code, 400)
        stored = str(self.cache.state_list("oauth_access")) + str(self.cache.state_list("oauth_refresh"))
        self.assertNotIn(tokens["access_token"], stored)
        self.assertNotIn(tokens["refresh_token"], stored)

    def test_wrong_verifier_and_unapproved_callback_never_get_access(self):
        client_id, code, _ = self.grant()
        response = self.exchange(client_id, code, "b" * 64)
        self.assertEqual(response.status_code, 400)
        self.assertEqual(self.cache.state_list("oauth_access"), [])
        denied = self.client.post("/register", json=dict(redirect_uris=["https://external.example/callback"],
            grant_types=["authorization_code", "refresh_token"], response_types=["code"]))
        self.assertEqual(denied.status_code, 400)

    def test_explicit_https_issuer_publishes_correct_discovery_and_requires_owner_consent(self):
        from freight.oauth import FreightOAuth
        provider = FreightOAuth(self.cache, self.owner, 'https://freight.carrier.example')
        self.assertEqual(provider.resource,'https://freight.carrier.example/mcp/')
        for invalid in ['http://external.example', 'https://x.example/path', 'https://user:pass@x.example', 'https://x.example?x=1']:
            with self.assertRaises(ValueError):
                FreightOAuth(self.cache, self.owner, invalid)
        with TestClient(create_app(self.cache,self.owner,issuer_url='https://freight.carrier.example'),base_url='https://freight.carrier.example') as client:
            response=client.get('/.well-known/oauth-authorization-server')
            self.assertEqual(response.status_code,200)
            self.assertEqual(response.json()['issuer'],'https://freight.carrier.example/')
            denied=client.post('/mcp/',json={'jsonrpc':'2.0','id':1,'method':'tools/list'},headers={'Accept':'application/json, text/event-stream'})
            self.assertEqual(denied.status_code,401)
