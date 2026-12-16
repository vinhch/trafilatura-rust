from parity.gen_url import host_shapes


def test_host_shapes_lists_the_five_shapes_in_order():
    assert host_shapes("github.io") == [
        "github.io",
        "x.github.io",
        "a.x.github.io",
        "X.GITHUB.IO",
        "x.github.io.",
    ]
