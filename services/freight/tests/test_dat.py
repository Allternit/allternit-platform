import tempfile
import unittest
from datetime import UTC, datetime, timedelta
from pathlib import Path
from fastapi.testclient import TestClient
from freight.api import create_app
from freight.cache import Cache
from freight.contracts import SourcePolicy


def grid(rate='$1,250.50'):
    headers = ['Load ID', 'Origin', 'Destination', 'Rate', 'Equipment']
    values = ['DAT-123', 'St Paul, MN', 'Chicago, IL', rate, 'Van']
    return dict(origin='https://one.dat.com', challenge=False, password=False,
        grids=[dict(headers=[dict(key=str(i), text=v) for i, v in enumerate(headers)],
                    rows=[[dict(key=str(i), text=v) for i, v in enumerate(values)]], truncated=True)])


class DatIntake(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.now = datetime(2026, 12, 11, tzinfo=UTC)
        policy = SourcePolicy(source='dat_one', methods=['dat_browser'], retention_seconds=300,
                              authorization_reference='synthetic acceptance only')
        self.cache = Cache(Path(self.temp.name)/'freight.sqlite', [policy], clock=lambda:self.now)
        self.token = 'synthetic-private-token-'+'x'*40
        self.context = TestClient(create_app(self.cache, self.token))
        self.client = self.context.__enter__()
        self.headers = {'Authorization':'Bearer '+self.token}

    def tearDown(self):
        self.context.__exit__(None,None,None)
        self.cache.close()
        self.temp.cleanup()

    def post(self, snapshot):
        return self.client.post('/v1/freight/dat/snapshot', json=snapshot, headers=self.headers)

    def test_phone_intake_retains_unknown_facts_and_expires_without_model_access(self):
        response = self.post(grid())
        self.assertEqual(response.status_code,200,response.text)
        self.assertEqual(response.json()['captured'],1)
        self.assertEqual(response.json()['completeness'],'truncated')
        self.assertNotIn('Chicago',response.text)
        self.assertEqual(self.cache.candidates(for_model=True),[])
        row = self.cache.candidates()[0]['observation']
        self.assertEqual(row['payload']['rate_cents'],125050)
        self.assertIsNone(row['payload']['coloading_permitted'])
        self.assertEqual(row['payload']['pieces'],[])
        self.assertIsNone(row['payload']['pickup']['latitude'])
        self.assertEqual(row['availability'],'unknown')
        self.now += timedelta(seconds=301)
        self.assertEqual(self.cache.candidates(),[])

    def test_rate_per_mile_is_never_total_revenue_and_reordered_cells_use_keys(self):
        snapshot = grid('$2.15/mi')
        snapshot['grids'][0]['rows'][0].reverse()
        self.assertEqual(self.post(snapshot).status_code,200)
        payload = self.cache.candidates()[0]['observation']['payload']
        self.assertIsNone(payload['rate_cents'])
        self.assertEqual(payload['pickup']['address'],'St Paul, MN')

    def test_challenge_signed_out_and_malformed_rows_do_not_import_partial_batches(self):
        for name in ['challenge','password']:
            snapshot=grid();snapshot[name]=True
            self.assertEqual(self.post(snapshot).status_code,403)
        snapshot=grid(); snapshot['grids'][0]['headers'][0]['text']='Age'
        self.assertEqual(self.post(snapshot).status_code,422)
        snapshot=grid(); snapshot['grids'][0]['rows'].append([dict(key='0',text='broken')])
        self.assertEqual(self.post(snapshot).status_code,422)
        self.assertEqual(self.cache.candidates(),[])

    def test_snapshot_cannot_accept_credentials_another_origin_or_unapproved_source(self):
        snapshot=grid();snapshot['cookies']='must never enter app'
        self.assertEqual(self.post(snapshot).status_code,422)
        snapshot=grid();snapshot['origin']='https://login.dat.com'
        self.assertEqual(self.post(snapshot).status_code,422)
        self.assertEqual(self.client.post('/v1/freight/dat/snapshot',json=grid()).status_code,401)
        self.cache.policies.clear()
        self.assertEqual(self.post(grid()).status_code,403)

    def test_oversized_snapshot_is_rejected_before_json_or_auth_processing(self):
        response=self.client.post('/v1/freight/dat/snapshot',content=b'x'*(8*1024*1024+1),headers=self.headers)
        self.assertEqual(response.status_code,413)
        self.assertEqual(self.cache.candidates(),[])
