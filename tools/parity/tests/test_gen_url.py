from parity.gen_url import (
    DECODE_PUNYCODE_NAMEPREP_INPUTS,
    DECODE_PUNYCODE_RAISES_INPUTS,
    DECODE_PUNYCODE_SHRINK_INPUTS,
    REGISTRABLE_RULES,
    decode_punycode_deviations,
    host_shapes,
    registrable_hosts,
)


def test_host_shapes_lists_the_five_shapes_in_order():
    assert host_shapes("github.io") == [
        "github.io",
        "x.github.io",
        "a.x.github.io",
        "X.GITHUB.IO",
        "x.github.io.",
    ]


def test_registrable_hosts_cover_the_listed_shapes():
    hosts = registrable_hosts()
    assert len(REGISTRABLE_RULES) == 12
    assert hosts[:5] == host_shapes("co.uk")
    for rule in REGISTRABLE_RULES:
        assert host_shapes(rule) == hosts[hosts.index(rule) : hosts.index(rule) + 5]
    for host in ["a.blogspot.com", "::ffff:1.2.3.4", "fe80::1%eth0", "0x7f.1", "a..b", "a.123", "", "x." + "é" * 60 + ".ck"]:
        assert host in hosts
    assert len(hosts) == len(set(hosts))


def test_nameprep_inputs_become_single_label_xn_hosts():
    def decode_punycode(host):
        if host in DECODE_PUNYCODE_RAISES_INPUTS:
            raise OverflowError(host)
        return "decoded" if host in DECODE_PUNYCODE_SHRINK_INPUTS else host

    nameprep, shrink, raises = decode_punycode_deviations(decode_punycode)
    hosts = [host for host, _, _ in nameprep]
    assert hosts == DECODE_PUNYCODE_NAMEPREP_INPUTS
    assert len(hosts) == 7
    for host in [*hosts, *DECODE_PUNYCODE_SHRINK_INPUTS]:
        assert host.isascii() and host.startswith("xn--") and "." not in host
    assert len(hosts[-1]) == 46
    assert [len(host) for host, _ in shrink] == [68]
    assert raises == DECODE_PUNYCODE_RAISES_INPUTS
