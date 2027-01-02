from unittest import TestCase
from unittest.mock import patch, MagicMock
import reconcile as r

class Domains(TestCase):
    @patch("reconcile.request")
    def test_exact_proof(self, lookup):
        record = {"name":"_allternit.store.org.", "type":16, "data":'"allternit=abc"'}
        lookup.return_value = {"Status":0, "Answer":[record]}
        self.assertTrue(r.verified("store.org", "abc"))
        self.assertFalse(r.verified("store.org", "a"))
        self.assertFalse(r.verified("other.org", "abc"))
        lookup.return_value["Answer"].append(dict(record, data='"allternit=second"'))
        self.assertFalse(r.verified("store.org", "abc"))
        lookup.return_value = {"Status":2}
        with self.assertRaises(ValueError):
            r.verified("store.org", "abc")

    def test_certificate_gate(self):
        data = {"hostname":"studio.org","id":"1","status":"active","ssl":{"status":"pending_validation"}}
        self.assertEqual(r.state(data,"studio.org"),"certificate")
        data["ssl"]["status"]="active"
        self.assertEqual(r.state(data,"studio.org"),"active")
        with self.assertRaises(ValueError):
            r.state(data,"other.org")

    @patch("reconcile.update")
    @patch.dict("os.environ", {"SITE_SAAS_ENABLED":"1", "SITE_DATABASE_URL":"x"})
    def test_requested_rows_first(self, update):
        pg=MagicMock()
        db=pg.connect.return_value.__enter__.return_value
        db.execute.return_value.fetchall.side_effect=[[], [("asked",), ("old",)]]
        db.execute.return_value.fetchone.side_effect=[(True,), "asked-row", "old-row"]
        with patch.dict("sys.modules", {"psycopg":pg}):
            r.main()
        query=next(c.args[0] for c in db.execute.call_args_list if "LIMIT 250" in c.args[0])
        order=query.split("ORDER BY")[1]
        self.assertLess(order.index("check_requested_at > checked_at"), order.index("NULLS FIRST"))
        self.assertIn("DESC", order)
        self.assertEqual([c.args[1] for c in update.call_args_list], ["asked-row","old-row"])

    @patch.dict("os.environ", {"SITE_SAAS_ENABLED":"0"})
    def test_disabled_exits_quietly(self):
        pg=MagicMock()
        with patch.dict("sys.modules", {"psycopg":pg}):
            self.assertIsNone(r.main())
        pg.connect.assert_not_called()

    @patch("reconcile.provider")
    @patch("reconcile.verified",return_value=False)
    def test_removed_proof_retires_certificate(self, verify, provider):
        db=MagicMock()
        r.update(db,("key","studio.org","abc",True,"cert"))
        provider.assert_not_called()
        self.assertIn("hosted_domain_cleanup",db.execute.call_args_list[0].args[0])
        self.assertIn("valid_until=NULL",db.execute.call_args.args[0])

    @patch("reconcile.provider")
    @patch("reconcile.verified",return_value=True)
    @patch.dict("os.environ", {"SITE_SAAS_MAX_HOSTS":"0"})
    def test_enrollment_closed_by_default(self, verify, provider):
        db=MagicMock()
        db.execute.return_value.fetchone.return_value=(0,)
        with self.assertRaises(ValueError):
            r.update(db,("key","studio.org","abc",True,None))
        provider.assert_not_called()
