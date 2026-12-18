from parity.gen_psl_measure import measure_hosts, measure_rows, read_psl_rules
from parity.gen_url import HK_PERSON, host_shapes


def test_measure_hosts_use_the_five_shapes_and_the_idn_other_form():
    hosts = measure_hosts(["co.uk", "xn--p1ai", "рф", "xn--ciqpn.hk"])
    for rule in ["co.uk", "xn--p1ai", "рф", "xn--ciqpn.hk", f"{HK_PERSON}.hk"]:
        assert set(host_shapes(rule)) <= set(hosts)
    # an ASCII rule has no other form
    assert len(measure_hosts(["co.uk"])) == 5
    # the unicode rule gets the xn-- form and the other way round, each with its five shapes
    assert set(measure_hosts(["рф"])) == set(host_shapes("рф")) | set(host_shapes("xn--p1ai"))
    assert set(measure_hosts(["xn--p1ai"])) == set(host_shapes("xn--p1ai")) | set(host_shapes("рф"))


def test_measure_hosts_drop_duplicates_across_sources():
    assert measure_hosts(["co.uk", "co.uk"]) == measure_hosts(["co.uk"])


def test_measure_rows_are_tab_separated_and_sorted():
    answers = {"b.com": "b.com", "a.com": None, "c.com": "c.com"}
    rows = measure_rows(["b.com", "a.com", "c.com"], answers.get)
    assert rows == ["a.com\t", "b.com\tb.com", "c.com\tc.com"]


def test_psl_rules_file_reads_one_rule_per_line(tmp_path):
    path = tmp_path / "rules.txt"
    path.write_bytes(b"com\r\n*.ck\r\n!www.ck\r\n\xd1\x80\xd1\x84")
    assert read_psl_rules(path) == ["com", "ck", "www.ck", "рф"]
