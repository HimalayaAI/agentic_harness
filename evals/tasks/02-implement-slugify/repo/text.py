def slugify(title: str) -> str:
    """Turn a title into a URL slug.

    - lowercase
    - runs of non-alphanumeric characters become a single hyphen
    - no leading or trailing hyphens
    - ASCII letters and digits only (drop accents: "Café" -> "cafe")

    slugify("Hello, World!") == "hello-world"
    slugify("  Ünïcödé -- Test  ") == "unicode-test"
    """
    raise NotImplementedError
