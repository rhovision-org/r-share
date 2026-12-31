import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from browser_fixtures import validate_separation


class BrowserFixtureSeparation(unittest.TestCase):
    def setUp(self):
        self.old = {"listing_uri": "rho:id:old", "unit_id": "old"}
        self.new = {"listing_uri": "rho:id:new", "unit_id": "new"}
        self.catalogue = {"providers": [{"listings": [{"uri": self.new["listing_uri"]}]}]}
        self.booked = ["booked", "booking"]
        self.free = ["free", 0]

    def test_distinct_booked_and_free(self):
        validate_separation(self.old, self.new, self.booked, self.free, self.catalogue)

    def test_consumed_listing_is_not_a_browser_fixture(self):
        with self.assertRaisesRegex(ValueError, "reuses"):
            validate_separation(self.old, self.old, self.booked, self.booked, self.catalogue)

    def test_booked_or_invalid_slot_rejected(self):
        for state in (self.booked, ["free", -1], ["free", True]):
            with self.assertRaisesRegex(ValueError, "witnessed free"):
                validate_separation(self.old, self.new, self.booked, state, self.catalogue)

    def test_wrong_catalogue_rejected(self):
        with self.assertRaisesRegex(ValueError, "does not point"):
            validate_separation(self.old, self.new, self.booked, self.free,
                                {"providers": [{"listings": [{"uri": self.old["listing_uri"]}]}]})

    def test_prior_unused_listing_not_claimed_consumed(self):
        with self.assertRaisesRegex(ValueError, "not been observed booked"):
            validate_separation(self.old, self.new, self.free, self.free, self.catalogue)


if __name__ == "__main__":
    unittest.main()
