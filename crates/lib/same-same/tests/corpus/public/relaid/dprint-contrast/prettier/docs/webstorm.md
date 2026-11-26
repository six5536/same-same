---
id: webstorm
title: WebStorm Setup
---

## JetBrains IDEs (WebStorm, IntelliJ IDEA, PyCharm, etc.)

WebStorm comes with built-in support for
Prettier. If you’re using other
JetBrains IDE like IntelliJ IDEA,
PhpStorm, or PyCharm, make sure you have
this
[plugin](https://plugins.jetbrains.com/plugin/10456-prettier)
installed and enabled in *Preferences /
Settings | Plugins*.

First, you need to install and configure
Prettier. You can find instructions on
how to do it
[here](https://www.jetbrains.com/help/webstorm/prettier.html#ws_prettier_install).

Once it’s done, you can do a few things
in your IDE. You can use the __Reformat
with Prettier__ action
(*Opt+Shift+Cmd+P* on macOS or
*Alt+Shift+Ctrl+P* on Windows and Linux)
to format the selected code, a file, or
a whole directory.

You can also configure WebStorm to run
Prettier on save (*Cmd+S/Ctrl+S*) or use
it as the default formatter
(*Opt+Cmd+L/Ctrl+Alt+L*). For this, open
*Preferences / Settings | Languages &
Frameworks | JavaScript | Prettier* and
tick the corresponding checkbox: __On
save__ and/or __On ‘Reformat Code’__
action.

![Example](/images/webstorm/prettier-settings.png)

By default, WebStorm will apply
formatting to all *.js, .ts, .jsx*, and
*.tsx* files that you’ve edited in your
project. To apply the formatting to
other file types, or to limit formatting
to files located only in specific
directories, you can customize the
default configuration by using
[glob patterns](https://github.com/isaacs/node-glob).

For more information, see
[WebStorm online help](https://www.jetbrains.com/help/webstorm/prettier.html).
