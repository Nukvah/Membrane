#!/usr/bin/env python3
"""gate.py's verdicts on made-up results, with no swarm: python3 tools/swarmbench/test_gate.py"""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate  # noqa: E402


def runs(scenario, per_seed):
    """{seed: [result, ...]} from {seed: [{metric: value}, ...]}."""
    return {seed: [{"scenario": scenario, "peak_pss_mib": 7.0, **r} for r in rs] for seed, rs in per_seed.items()}


def same_runs(scenario, values, seeds=(1, 2, 3)):
    return runs(scenario, {s: [dict(values), dict(values)] for s in seeds})


RARE = {"finish_s": 43.0, "t90_s": 39.0, "first_block_s": 0.12, "first_piece_s": 0.4, "rare_done_s": 36.7,
        "rare_before_gone": 40}


class Bands(unittest.TestCase):
    def test_floors_by_kind(self):
        s = gate.summarize("rare", same_runs("rare", RARE))["metrics"]
        self.assertEqual(s["finish_s"]["band"], 0.86)  # 2 % of 43 s
        self.assertEqual(s["t90_s"]["band"], 0.78)
        self.assertEqual(s["first_block_s"]["band"], 0.05)  # start-up: at least 0.05 s
        self.assertEqual(s["rare_before_gone"]["band"], 0.0)  # a count: no band

    def test_spread_widens_the_band(self):
        s = gate.summarize("rare", runs("rare", {1: [dict(RARE), {**RARE, "first_piece_s": 0.9}]}))
        self.assertEqual(s["metrics"]["first_piece_s"]["band"], 0.5)

    def test_one_seed_without_a_value_is_none(self):
        r = same_runs("rare", RARE)
        r[2][1]["rare_done_s"] = None
        self.assertIsNone(gate.summarize("rare", r)["metrics"]["rare_done_s"]["value"])


class Verdicts(unittest.TestCase):
    base = gate.summarize("rare", same_runs("rare", RARE))

    def check(self, **changed):
        return gate.compare("rare", self.base, gate.summarize("rare", same_runs("rare", {**RARE, **changed})))

    def test_same(self):
        self.assertEqual(self.check()[0], "same")

    def test_any_metric_worse_fails(self):
        verdict, note, bad = self.check(t90_s=40.5)
        self.assertEqual((verdict, bad), ("worse", {"t90_s"}))
        self.assertIn("t90 39.0 -> 40.5", note)

    def test_start_metric_worse(self):
        self.assertEqual(self.check(first_block_s=0.3)[2], {"first_block_s"})

    def test_within_band_is_same(self):
        self.assertEqual(self.check(finish_s=43.5, first_block_s=0.16)[0], "same")

    def test_better(self):
        self.assertEqual(self.check(finish_s=41.0)[0], "better")

    def test_worse_beats_better(self):
        self.assertEqual(self.check(finish_s=41.0, rare_done_s=40.0)[0], "worse")

    def test_count_drop_is_worse(self):
        self.assertEqual(self.check(rare_before_gone=39)[2], {"rare_before_gone"})
        self.assertEqual(self.check(rare_before_gone=40)[0], "same")

    def test_lost_metric_is_worse(self):
        self.assertEqual(self.check(rare_done_s=None)[2], {"rare_done_s"})

    def test_did_not_finish(self):
        self.assertEqual(self.check(finish_s=None)[0], "worse")

    def test_old_baseline_reads(self):
        old = {"time_s": 43.0, "band_s": 0.86, "peak_pss_mib": 7.0}
        now = gate.summarize("rare", same_runs("rare", {**RARE, "t90_s": 99.0}))
        verdict, note, _ = gate.compare("rare", old, now)
        self.assertEqual(verdict, "same")  # t90 is new to that baseline, not worse
        self.assertIn("t90 99.0", note)

    def test_seeder_main_is_copy(self):
        base = gate.summarize("seeder", same_runs("seeder", {"copy_s": 33.0, "peers_all_done_s": 130.0}))
        now = gate.summarize("seeder", same_runs("seeder", {"copy_s": 33.0, "peers_all_done_s": 140.0}))
        self.assertEqual(base["time_s"], 33.0)
        self.assertEqual(gate.compare("seeder", base, now)[2], {"peers_all_done_s"})

    def test_memory(self):
        now = gate.summarize("rare", runs("rare", {s: [{**RARE, "peak_pss_mib": 9.0}] for s in (1, 2, 3)}))
        self.assertEqual(gate.compare("rare", self.base, now)[2], {"memory"})


class Confirm(unittest.TestCase):
    base = gate.summarize("rare", same_runs("rare", RARE))

    def now(self, **changed):
        return gate.summarize("rare", same_runs("rare", {**RARE, **changed}))

    def test_noise_passes(self):
        verdict, note = gate.settle("rare", self.base, self.now(t90_s=41.0), lambda n: self.now(), 1)
        self.assertEqual(verdict, "same")
        self.assertIn("noise", note)

    def test_worse_twice_fails(self):
        verdict, _ = gate.settle("rare", self.base, self.now(t90_s=41.0), lambda n: self.now(t90_s=41.0), 1)
        self.assertEqual(verdict, "worse")

    def test_a_different_metric_worse_is_noise(self):
        verdict, _ = gate.settle("rare", self.base, self.now(t90_s=41.0), lambda n: self.now(finish_s=45.0), 1)
        self.assertEqual(verdict, "same")

    def test_no_confirm(self):
        self.assertEqual(gate.settle("rare", self.base, self.now(t90_s=41.0), None, 0)[0], "worse")

    def test_self_check_is_never_noise(self):
        now = {**self.now(), "self_checks": 1, "self_check_first": "stuck"}
        self.assertEqual(gate.settle("rare", self.base, now, lambda n: self.fail("re-ran"), 1)[0], "worse")

    def test_not_rerun_when_fine(self):
        self.assertEqual(gate.settle("rare", self.base, self.now(), lambda n: self.fail("re-ran"), 1)[0], "same")



class Loads(unittest.TestCase):
    def test_more_dht_queries_is_worse_past_its_band(self):
        dht = {"finish_s": 30.0, "dht_peers_s_launch": 2.0, "metadata_s_launch": 2.5, "first_piece_s_launch": 3.0,
               "dht_queries": 100}
        base = gate.summarize("dht-cold", same_runs("dht-cold", dht))
        self.assertEqual(base["metrics"]["dht_queries"]["band"], 10.0)  # 10 %, at least 5
        more = gate.summarize("dht-cold", same_runs("dht-cold", {**dht, "dht_queries": 120}))
        fewer = gate.summarize("dht-cold", same_runs("dht-cold", {**dht, "dht_queries": 80}))
        self.assertEqual(gate.compare("dht-cold", base, more)[0], "worse")
        self.assertEqual(gate.compare("dht-cold", base, fewer)[0], "better")


if __name__ == "__main__":
    unittest.main()
