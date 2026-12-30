# The workbench inside another app

An app of its own that has the workbench as a package.  Its test looks whether
all that comes with the workbench is found from there too: the core, the
words, the marks, the map, the fonts and the tour.

    flutter create --platforms=macos .    # or linux, windows
    flutter test integration_test/inside_test.dart -d macos

`lib/main.dart` has an extension that adds a little of everything it can;
`integration_test/extension_test.dart` looks whether it is there.
