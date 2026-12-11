"""Privacy regression: the phone/desktop snapshot must drop unrelated columns."""
import json
import unittest
from playwright.sync_api import sync_playwright
from freight.dat import SNAPSHOT


class DatDomPrivacy(unittest.TestCase):
    def test_dom_snapshot_keeps_only_allowed_columns_and_no_credentials(self):
        with sync_playwright() as playwright:
            browser=playwright.chromium.launch(channel='chrome', headless=True,
                args=['--disable-features=MacAppCodeSignClone'])
            try:
                page=browser.new_page()
                page.route('**/*',lambda route:route.fulfill(content_type='text/html',body='''
                <input type=password value="private-password">
                <table><thead><tr><th>Load ID</th><th>Origin</th><th>Destination</th><th>Private notes</th></tr></thead>
                <tbody><tr><td>TEST-1</td><td>St Paul, MN</td><td>Chicago, IL</td><td>private-contact-data</td></tr></tbody></table>'''))
                page.goto('https://one.dat.com/')
                snapshot=page.evaluate(SNAPSHOT)
                self.assertTrue(snapshot['password'])
                self.assertEqual(snapshot['origin'],'https://one.dat.com')
                self.assertEqual([h['text'] for h in snapshot['grids'][0]['headers']],['Load ID','Origin','Destination'])
                self.assertNotIn('private-password',json.dumps(snapshot))
                self.assertNotIn('private-contact-data',json.dumps(snapshot))
                self.assertEqual(len(snapshot['grids'][0]['rows'][0]),3)
            finally:
                browser.close()
