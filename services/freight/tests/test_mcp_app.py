import tempfile
import json
import unittest
from pathlib import Path
from fastapi.testclient import TestClient
from freight.api import create_app
from freight.cache import Cache


class McpAppAcceptance(unittest.TestCase):
    def test_authenticated_streamable_protocol_and_mobile_sized_resource(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Cache(Path(directory) / "freight.sqlite", [])
            try:
                token = "synthetic-" + "x" * 40
                with TestClient(create_app(cache, token), base_url="http://127.0.0.1:8768") as client:
                    headers = {"Authorization": "Bearer " + token, "Accept": "application/json, text/event-stream"}
                    def rpc(method, params=None):
                        response = client.post("/mcp/", headers=headers, json=dict(jsonrpc="2.0", id=1, method=method, params=params or {}))
                        self.assertEqual(response.status_code, 200, response.text[:500])
                        value = response.json()
                        self.assertNotIn("error", value)
                        return value["result"]
                    initialized = rpc("initialize", dict(protocolVersion="2025-11-25", capabilities={}, clientInfo=dict(name="freight-acceptance", version="1")))
                    headers["MCP-Protocol-Version"] = initialized["protocolVersion"]
                    tools = {tool["name"]: tool for tool in rpc("tools/list")["tools"]}
                    self.assertEqual(tools["freight_open"]["_meta"]["ui"]["resourceUri"], "ui://freight/dispatch")
                    self.assertEqual(tools["freight_review"]["_meta"]["ui"]["visibility"], ["app"])
                    self.assertFalse(tools["freight_optimize"]["annotations"]["readOnlyHint"])
                    resources = rpc("resources/list")["resources"]
                    self.assertEqual({resource["uri"] for resource in resources}, {"ui://freight/dispatch", "ui://freight/driver"})
                    for resource in resources:
                        content = rpc("resources/read", dict(uri=resource["uri"]))["contents"][0]
                        self.assertEqual(content["mimeType"], "text/html;profile=mcp-app")
                        self.assertLess(len(content["text"].encode()), 2 * 1024 * 1024, "Android host rejects larger resources")
            finally:
                cache.close()

    def test_operator_demo_and_import_work_inside_mcp_without_model_permission(self):
        from freight.contracts import SourcePolicy
        with tempfile.TemporaryDirectory() as directory:
            cache=Cache(Path(directory)/'freight.sqlite',[SourcePolicy(source='synthetic',methods=['fixture','manual_json'],
                authorization_reference='synthetic regression only',model_processing_permitted=False)])
            try:
                token='synthetic-'+ 'x'*40
                with TestClient(create_app(cache,token),base_url='http://127.0.0.1:8768') as client:
                    def call(name,args=None):
                        response=client.post('/mcp/',headers={'Authorization':'Bearer '+token,'Accept':'application/json, text/event-stream'},
                            json=dict(jsonrpc='2.0',id=1,method='tools/call',params=dict(name=name,arguments=args or {})))
                        self.assertEqual(response.status_code,200)
                        return response.json()['result']
                    seeded=call('freight_demo')
                    self.assertFalse(seeded.get('isError',False),str(seeded))
                    result=call('freight_workspace')
                    self.assertFalse(result.get('isError',False),str(result))
                    workspace=result.get('structuredContent') or json.loads(result['content'][0]['text'])
                    self.assertEqual(len(workspace['candidates']),4)
                    result=call('freight_candidates')
                    candidates=result.get('structuredContent') or json.loads(result['content'][0]['text'])
                    self.assertEqual(candidates['candidates'],[])
                    batch=dict(method='manual_json',completeness='unknown',observations=[workspace['candidates'][0]['observation']])
                    batch['observations'][0].pop('content_hash',None)  # cache metadata is not an import field
                    imported=call('freight_import_operator',dict(batch=batch))
                    self.assertFalse(imported.get('isError',False),str(imported))
                    denied=call('freight_import',dict(batch=batch))
                    self.assertTrue(denied['isError'])
            finally:
                cache.close()
