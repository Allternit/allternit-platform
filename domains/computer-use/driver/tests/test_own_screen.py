"""Allternit Live own screen: where the agents' hidden display goes (one corner of
the person's arrangement, never an edge) and where the pointer guard sends a
pointer that still lands on it. Pure geometry, no screen.
Run: pytest domains/computer-use/driver/tests/test_own_screen.py"""

import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "arc"))

from arc_cua.backends.macos_parking import corner_origin, nearest_point  # noqa: E402

LAPTOP = (0.0, 0.0, 1512.0, 982.0)
MONITOR = (1512.0, 0.0, 2560.0, 1440.0)  # right of the laptop, taller


class CornerTest(unittest.TestCase):
    def test_one_display_meets_it_at_the_bottom_right_corner(self):
        self.assertEqual(corner_origin([LAPTOP], (1920, 1080)), (1512.0, 982.0))

    def test_takes_the_farthest_corner_that_no_display_touches(self):
        # The monitor's corner is farthest out and free.
        self.assertEqual(corner_origin([LAPTOP, MONITOR], (1920, 1080)), (4072.0, 1440.0))

    def test_never_lands_on_or_beside_another_display(self):
        below = (1512.0, 982.0, 1000.0, 800.0)  # sits exactly on the laptop's corner spot
        origin = corner_origin([LAPTOP, below], (1920, 1080))
        self.assertEqual(origin, (2512.0, 1782.0))  # off that display's own corner instead
        self.assertIsNone(corner_origin([], (1920, 1080)))


class NearestPointTest(unittest.TestCase):
    def test_pointer_goes_back_to_the_closest_point_inside_the_persons_displays(self):
        self.assertEqual(nearest_point((1600.0, 1000.0), [LAPTOP]), (1511.0, 981.0))
        self.assertEqual(nearest_point((1600.0, 1500.0), [LAPTOP, MONITOR]), (1600.0, 1439.0))
        self.assertIsNone(nearest_point((5.0, 5.0), []))


if __name__ == "__main__":
    unittest.main()
