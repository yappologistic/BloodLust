# Changelog

## Unreleased

The extension:

- In Firefox and its kin a stream or a film is known by its first bytes, too, where a server does not say what it
  sends.
- The bar finds the files of a video that the page puts together itself, and not only its streams.

## 1.1.0 (2026-12-31)

Downloads:

- Files on FTP servers are downloaded like all others, in several parts and with a pause.
- A data limit: so many gigabytes in so many hours, for all downloads together. What is left waits and
  goes on by itself when the time is over.
- After a new link for a download whose unfinished file is gone, the size of the old one still counted.
  With a server that names no size, the file could end up broken.

The window:

- The dialog for new links can look into a zip and lists its files before you download it.
- For a link to a web page it finds the files that the page leads to, and those of the pages behind it at
  the same site.
- The menu of the chosen downloads saves their links to a file, and the dialog for new links opens such a
  file.
- A small window can ask about a download from the browser, show its progress, and open the file or its
  folder. It is turned on in the settings, under Browser.

Windows:

- `bloodlust.exe` has its icon, so the taskbar and shortcuts show it.
- The window shows above the others when it has a question, for example about a download from the browser.
  It used to open behind the browser.
- A finished file is marked as one from the network, and the virus scanner of the computer looks at it,
  as with a browser.

The extension:

- A bar over a video that plays can download it with one click. It is turned on in the settings of the
  extension.

Thanks to iamtyroon, who built these.

## 1.0.1 (2026-12-29)

Only repairs.

Downloads:

- With some servers that give parts to one connection and all of the file to others, a file could end as
  finished and be broken. Its size was right, its content was not.
- Files come from more servers: those that date the file anew each time, that forbid a second
  connection, that call all of the file a part, that name the packing wrongly, and old ones that
  redirect to names with other letters.
- An impossible size from a server no longer ends the app at each start.
- When a server gives no parts after all, a small file is fetched again in one go, and with a large one you
  are told that starting over helps. It failed again and again without a word about that.
- Changing the checksum while it is worked out does not make a good file count as damaged.
- With space reserved at once, a paused download no longer says that there is not enough room.
- A download whose queue is gone can be started again, and a queue that may run around the clock is not
  interrupted once a day.
- A proxy is not told a login that stands in a link.

The window:

- The blood in the bars glides again where a graphics card draws it. It moved in small jumps.
- The fields for a proxy can be written in, and Tab goes from one to the next.
- What is written in a field of the settings is kept when the window is closed or the app quits.
- A queue keeps its hour when a hand of the dial is only touched, and queues can be seen in a low window.
- A stream that is paused keeps its bar and its percentage.
- A name in the dialog for new links is left alone while it is being written.
- The cursor stays in a field after Return, dialogs open in their first field, and keys do nothing in a
  list that nobody sees.
- The space bar and Return press the button that has the focus, and not the list beside it.
- With the details open in a window of middle width, the buttons do not cover the speed any more.

Windows:

- The uninstaller also removes a shortcut that Windows is just reading.

The extension:

- It takes all links of a page also when the site has many cookies, and leaves the downloads of forms
  to the browser. Sites that you leave to the browser may have any letters in their name.

## 1.0.0 (2026-12-28)

The first release.

- Downloads over up to 32 connections, which take over from each other as they get done.
- Goes on where it stopped, also after a crash, and never mixes two versions of a file.
- Queues with a schedule, speed limits for everything, for a queue, a server or one download.
- Streams (HLS), checksums, categories with folders, and many links at once from a pattern.
- An extension for Chromium and Firefox that takes downloads over, and a command line.
- Five themes, three kinds of list, a mini window, and layouts for small and wide windows.
