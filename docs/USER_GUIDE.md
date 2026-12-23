# FreeBV user guide

This guide walks through everything FreeBV does, in the order you are likely
to need it. On a Mac, read **Ctrl** as **Cmd**. Every keyboard shortcut can
be changed in **Settings > Keyboard**; this guide uses the defaults.

- [Opening files](#opening-files)
- [Moving around the board](#moving-around-the-board)
- [Selecting parts, pins and nets](#selecting-parts-pins-and-nets)
- [Searching](#searching)
- [Net tracing](#net-tracing)
- [PDF schematics](#pdf-schematics)
- [Notes](#notes)
- [Meter readings](#meter-readings)
- [Library](#library)
- [Repair jobs](#repair-jobs)
- [Diagnostic guides](#diagnostic-guides)
- [Donor boards](#donor-boards)
- [Servers](#servers)
- [AI help](#ai-help)
- [What is shown on the board](#what-is-shown-on-the-board)
- [Themes and colours](#themes-and-colours)
- [Settings](#settings)
- [Screenshots and export](#screenshots-and-export)

## Opening files

![The start page](screenshots/guide-start.png)

You can open a board in any of these ways:

- Click **Open board…** on the start page, or choose **File > Open…**
  (**Ctrl+O**).
- Pick it from **Recent files** on the start page, or **File > Open
  recent**. Right-click a recent file on the start page for **Remove from
  Recents** or **Show in Folder** (**Show in Finder** on a Mac).
- Drag the file from your file manager onto the FreeBV window.
- Double-click it, once FreeBV is the default app for board files (see
  below).

FreeBV works out the format from what is inside the file, not from its name,
so a `.brd` from any program opens correctly. See [FORMATS.md](FORMATS.md)
for the full list.

**PDFs.** A PDF opened on its own (a schematic, a layout drawing) fills the
window. A PDF opened or dropped while a board is open becomes that board's
schematic. See [PDF schematics](#pdf-schematics).

**Board photos.** Put a photo named `<board>-top.jpg` or
`<board>-bottom.jpg` (`.png` works too) next to the board file, and FreeBV
shows it under that side of the board. Change its opacity in Settings, and
turn it on or off with **Layers > Board photo**.

**Encrypted ASUS FZ files.** FreeBV does not include the decryption key and
never downloads one by itself. The first time you open an encrypted FZ file
it asks for a key: paste it, load it from a file, or download it from an
address you type. The key is kept in your settings (**Settings > Advanced >
Decryption keys**). Unencrypted FZ files open without a key.

**ASUS CAE files** are laid out like FZ files but use a different key.
FreeBV asks for it the same way and keeps it apart from the FZ key.

**XZZ PCB files.** The part data in XZZ `.pcb` files is encrypted too, and
FreeBV asks for that key the same way (16 hexadecimal digits) and keeps it
in **Settings > Advanced > Decryption keys**. FreeBV is not set as the default app for
`.pcb`, because other programs use that extension; open these files from
FreeBV or drag them onto the window.

XZZ files draw the top and the bottom of a board next to each other. FreeBV
puts the bottom behind the top, so you can flip the board as usual (or press
`B` to see both sides at once). When it cannot tell how the two halves fit
together, it shows them side by side as the file draws them.

**Default app for file types.** **File > Default app for file types** lets
you tick which board types (and PDFs, if you like) open in FreeBV when you
double-click them. It only changes things for your user account.

## Moving around the board

| To | Mouse | Keys |
|---|---|---|
| Pan | drag with the left or right button | arrow keys (Shift for bigger steps) |
| Zoom | mouse wheel, or pinch on a touchpad | `+` and `-` (Shift for bigger steps) |
| Fit the whole board | | `F` or `Home` |
| Flip to the other side | middle click (flips around the pointer) | `Space` |
| Rotate | | `,` and `.` |
| Flip vertically | | `V` |
| Mirror | | `M` |
| Both sides at once (butterfly) | | `B` |

The toolbar has buttons for the same things, in groups: open and
back/forward, search, zoom and rotate, then the side control (**Top**,
**Bottom**, **Both**; **Both** is the butterfly view), **Flip Vertical**,
**Mirror** and the **Hidden parts** pop-up. **AI Help**, **Schematic**,
**Inspector** and **Shortcuts** sit on the right. Turn off **Settings > Appearance > Show
toolbar labels** for icons only. The side control shows which side you are
looking at; **Layers > Side label** also puts `TOP` or `BOTTOM` on the
board.

The minimap in the corner shows where you are; click or drag in it to
move. The small **–** on its frame folds it into a **Minimap** chip; click
the chip to bring it back (also **View > Minimap**).

![Butterfly view shows both sides next to each other](screenshots/guide-butterfly.png)

In the butterfly view a selected net is joined across the two halves by a
single faint line, between its closest pads on the two sides. Point at one
of its pads and a brighter line shows the nearest pad of the net on the
other side. Turn the lines off in **Settings > Navigation > Net tracing**
(**Butterfly view: join the net across the two halves**).

## Selecting parts, pins and nets

![A selected net, with the Inspector on the right](screenshots/readme-board.png)

- **Click a pin** to select its net. Every pin on that net lights up, and
  lines join them. The Inspector on the right lists the pins on the net,
  the nets linked to it through small parts, and any notes and readings.
- **Click a part** to select it. **Ctrl+click** adds more parts to the
  selection.
- **Esc** clears the selection.
- **Hover** over anything to see its name in the status bar at the bottom,
  with more detail in a tooltip.
- **Right-click** for a menu: select the net or part, copy its name, zoom to
  it, add a note, or find it in the schematic (the first item).
  **Alt+click** (**Option-click** on a Mac) on a part or pin searches the
  schematic straight away.

**Pin colours.** Signal pins are warm orange, ground pins grey, and pins
that connect to nothing (`NC`) blue, so they tell apart without relying on
red and green. The selected net is cyan, test points a
violet diamond. A legend in the bottom-left corner of the board says so;
turn it off with **Layers > Pin colour legend**.

**Ground and not connected pins.** Clicking a ground pin selects its part
rather than the huge ground net, and `NC` pins ignore clicks. You can still
find ground through search, the schematic or the Inspector. Turn this off
in Settings if you prefer.

**Hidden parts.** Press `H`, or use the **Hidden parts** pop-up on the
toolbar, to choose how parts without useful pins (for
example mounting holes, or parts where every pin is ground) are shown:
**Hide**, **Dim** (shown but not clickable) or **Show**. Choose which parts
count in **Settings > General > Hidden parts**.

## Searching

![Search finds names as you type](screenshots/guide-search.png)

Press **Ctrl+F** or `/` and start typing a part, net or pin name. Results
appear as you type:

- Exact names come first, then names that start with or contain what you
  typed.
- Underscores and other separators don't matter: `pp3v3s5` finds
  `PP3V3_S5`.
- Small typos are forgiven; the letters only need to be in order.
- Type a part and pin number, like `U4.37` or `U4-37`, to go straight to a
  pin.
- When nothing matches, **Did you mean** offers the closest real names on
  the board (`U1O` offers `U10`). Click one to jump to it.

Use **Up** and **Down** to pick a result (it is outlined on the board), and
**Enter** to jump to it.

**Multisearch** (**Ctrl+M**) takes several part names and shows the nets
they have in common, which is handy for finding how two chips connect.

## Net tracing

![Net tracing follows the selected net through small parts](screenshots/guide-net-trace.png)

Power and signals often pass through a resistor, coil or fuse and carry on
under a new name. Net tracing follows them for you. Press `T` (or use
**Trace** in the Inspector) to choose how
many parts deep to follow, from off to 3. Each net it reaches gets its own
colour, and the parts it crosses are marked.

Choose which parts count as links in **Settings > Navigation > Net tracing**: fuses,
coils and ferrite beads, jumpers, and resistors up to a value you set.

Press `C` to switch the net lines between a **spider web** (each pin joined
to a near neighbour, the shortest set of lines that reaches every pin; the
default), a **constellation** (one path that visits every pin in turn) and
a **star** (every pin joined to the one you clicked).

![Spider web net lines join each pad to a near neighbour](screenshots/net-lines-spider-web.png)

Net lines are dashed, with a soft glow on dark themes, the net's pads take
the line colour, and the other pads fade back so the net stands out. A
line to a pad on the other side of the board is fainter and ends in a small
ring. Each of these can be turned off in **Settings > Navigation > Net tracing**.

**Where to probe** in the Inspector lists the five pads of the selected
net that are easiest to reach with a meter probe: test points first, then
resistors, capacitors and coils, top side before bottom, bigger pads before
smaller ones. Click one to jump to it.

## PDF schematics

![Board and schematic side by side](screenshots/readme-schematic.png)

The schematic pane opens beside the board once a PDF is loaded.

**Opening a schematic.** If the PDF's name starts with the board's name
(`board.pdf`, `board-schematic.pdf`), it opens with the board by itself.
Otherwise use **Schematic > Open PDF…**, pick one from **Schematic > PDFs
next to this board**, or drop the PDF onto the window. FreeBV remembers
which schematic goes with each board.

**Board to schematic.** Right-click a part or pin on the board (or use the
Inspector's **Schematic** button) and FreeBV finds it in the PDF. **F3**
and **Shift+F3** go to the next and previous place it appears.

**Schematic to board.** Right-click or double-click a name in the PDF. The
matching part or net is selected on the board, which zooms to it.

**In the pane:** drag to pan, wheel to zoom, **Page Down** and **Page Up**
to change page, and the search box to search the PDF's text. Dock the pane
right, left or at the bottom from **Schematic > Dock**, drag its edge to
resize, or tick **In its own window** to pop it out (useful on a second
screen).

When a name is not in the schematic exactly as on the board, FreeBV tries
close variants (without a sheet path, without `/` or `~` marks, with or
without a suffix like `_REG`) and tells you which one it found.

**Part Find** (**Schematic > Part Find…**) searches a whole folder of PDFs
for places where several words appear close together, like
`1uF 16V 0201`. Opening a result loads that schematic at the spot, and the
board with a matching name if there is one.

## Notes

![Notes on a part, shown on the board and in the Inspector](screenshots/guide-notes.png)

Right-click a part, pin or net and choose **Add note to…**. Write whatever
you like ("Reflowed, still no 3V3") and click **Save**. Parts and pins with
notes get a small marker on the board, and the Inspector lists every note
on the board under **Notes on this board**. Click a note there to jump to
it, or **Edit** it (the edit window also has **Delete**).

Notes are saved for each board automatically, so they are there the next
time you open it.

## Meter readings

![Readings recorded on nets](screenshots/guide-readings.png)

Select a net, and type what you measured into the **Readings** box in the
Inspector: `0.45` or `452mV` for diode mode, `3.3` for voltage, `1.2k` or
`OL` for resistance. FreeBV shows the latest reading next to the net on the
board (turn this off with **Layers > Measured values**) and keeps them with
the board's notes.

**Live multimeter.** Many meters come with a logging program that writes
each reading to a text file (often called `mmdata.txt`). In
**Settings > Advanced > Multimeter**, tick **Read the meter file** and choose that
file. FreeBV shows the live value, says when it is stable, and **R**
records it on the selected net.

**Diode values from the board file.** Some XZZ `.pcb` boards come with
diode-mode readings for thousands of pins, taken by whoever made the file.
FreeBV keeps these apart from your own readings and always marks them
"file": the Inspector's board line says how many pins have one
(`Diode values in the file: 3712 pins`), a selected net shows
`Diode (file): 342 mV on 3 of 5 pins`, and the pin lists and pin tooltips
give each pin's value (`diode 342 mV`, `OL` for an open line). Zoomed in,
the value is drawn above each pin (`342`, `OL`), once pins are as big as
for measured values (**Value labels from** in **Settings**). **View > Diode values
(file)** or `D` shows or hides them; boards without values show nothing.

## Library

![The library finds boards and schematics by any word in their name](screenshots/guide-library.png)

**File > Library…** (**Ctrl+L**) keeps an index of your folders of boards
and schematics. Click **Add folder…**, and FreeBV scans it in the
background. Then type any part of a name, like a board code `820-00165` or
a model, to find the board and its schematics. The list under **Schematics
next to the open board** gives quick access to PDFs beside the current
board.

## Repair jobs

![Repair jobs](screenshots/guide-jobs.png)

**File > Repair jobs…** (**Ctrl+J**) is a simple job list for your bench.
Click **New job**, then fill in the customer's complaint and your notes
(measurements, parts replaced, next steps). **Use open board** links the
job to the board you have open. Set its status to **Open**, **Waiting for
parts**, **Fixed** or **Not fixed**; finished jobs drop out of the list
until you tick **Closed too**. Everything saves as you
type. Set your name in **Settings > General > Repair jobs** so it is filled in on new
jobs.

## Diagnostic guides

![A diagnostic guide, one step at a time](screenshots/guide-guides.png)

**File > Diagnostic guides…** (**Ctrl+Alt+G**) shows step-by-step checks for
the open board. Each step can point at a net, part or pin, which FreeBV
shows on the board. Use `[` and `]` to go to the previous and next step.

A guide is a plain text file in the `guides` folder of FreeBV's data folder
(**Open folder** in the window takes you there), so anyone can write one
and share it:

```text
# No power, 820-00165
boards: 820-00165, J680
A short introduction.

## Check the main power rail
Measure PPBUS_G3H to ground. It should read about 12.5 V.
net: PPBUS_G3H
link: https://example.com/ppbus-explained

## Check the charger chip
part: U7000
pin: U7000.3
expect: diode 0.3..0.6 V
```

`#` starts the guide and each `##` starts a step. `boards:` lists words
that appear in the board file names it is for (leave it out to match every
board). In a step, `net:`, `part:` and `pin:` say what to show, `link:`
adds a web link and `expect:` gives what a good board reads there. Every
other line is the step's text.

**Guided repair.** Following a guide records your results. Type the reading
under the step and press **Check** (or Enter): FreeBV passes or fails the
step against its `expect:` value. Or press **Pass**, **Fail** or **Skipped**
yourself, with an optional note. The next open step comes up, and when
every step has a result FreeBV shows them all. **Results** shows them at any
time; **Copy report** copies them as text for a repair job or a message.
Results are kept per board, and an unfinished run is picked up where you
left it.

![The results of a guided repair](screenshots/guide-guide-results.png)

`expect:` takes a quantity word (`diode`, `voltage`, `resistance`,
`capacitance`, `current`, `frequency`, `continuity`) or a unit, and one of:

| Write | Means |
|---|---|
| `12.5 V` | within 10 % of 12.5 V |
| `12.5 V ±5%` or `3.3 V +- 0.1` | within that much |
| `diode 0.3..0.6 V`, `0.3 - 0.6 V`, `300 to 600 mV` | a range |
| `resistance > 100k`, `continuity < 2` | above or below |
| `resistance OL` | open circuit |

A line FreeBV cannot read stays in the step's text, so a typo is easy to spot.

## Donor boards

![Searching donor boards for 10k resistors](screenshots/guide-donors.png)

**View > Donor boards** keeps a list of boards you keep for parts. Open a
donor's boardview and click **Add this board as a donor** (give it a name
such as "A2338, liquid damage"); FreeBV keeps a copy of its parts list, so
you can search every donor without opening them.

Type a value or package (`10uF 0603`, `100n`) to find parts still on a
donor, or select a part on the open board and click **Like selected part**
to find ones with the same value, package and pin count. Spaces, case and
`µ`/`u` do not matter. Click **Mark taken** when you take a part off; the **Taken** list below
has **Put back** in case it was a mistake.

A safety filter holds back parts that should not be swapped from a donor
without care: parts on RF nets (`ANT`, `RF`, `LNA`), on a regulator's
feedback or sense nets (`FB`, `VFB`, `COMP`, `ISEN`, `CSP`, ...), and in a
switching regulator's power stage (`LX`, `PHASE`, `UGATE`, `BOOT`, a net
ending in `SW`, ...). They are listed apart under **Held back by the safety
filter**, each with the net that caused it. Many boardview formats carry
no values or packages; search by part name works for those.

## Servers

![Adding a server and checking its certificate](screenshots/guide-servers.png)

A FreeBV server ([FreeBV_SRV](https://github.com/MMorokk/FreeBV_SRV)) keeps
boards, schematics and notes for a shop, a team or a community. **File >
Servers…** lists the servers you use.

**Adding a server.** Click **Add a server…**, type the address the server's
admin gave you (such as `shop.example.com` or `192.168.1.20:8443`) and click
**Check**. Most home and shop servers use their own (self-signed)
certificate: FreeBV shows its fingerprint, a long code like `B9:3E:B5:…`.
Ask the admin for the fingerprint printed at the server, tick **The
fingerprint matches** only if it does, and click **Add server**. From then
on FreeBV refuses any other certificate from that address, so nobody can
pretend to be your server.

**Signing in.** Pick the server, enter your username and password and click
**Sign in**. If your account has two-factor sign-in, FreeBV then asks for
the 6-digit code from your authenticator app. FreeBV never saves your
password; it keeps the sign-in session until you click **Sign out**.

**Joining.** Under **Create an account**, paste an invite if you were sent
one. Servers that review new people show their questions; answer them and
click **Send request**, then come back later and click **Check now**.

**Servers on your network.** When adding a server, FreeBV lists the
servers it finds on your local network under **On this network**; click
one to fill in its address. **Look again** searches once more. Servers
announce themselves unless their admin turned it off.

**First setup of a new server.** A brand-new server prints a one-time setup
token in its log. Add the server, choose **First setup**, paste the token
and pick your admin username and password.

**Finding and opening devices.** Once signed in, the server's **Devices**
page lists what you may open: everything public on the server and your own
private devices. Type a name, board number or tag and press Enter, or tick
**Only mine**. Search also looks inside the files: type a part (`U3100`), a
chip or value (`CD3217`), a net (`PP3V3_S5`) or words from a schematic, and
each device shows what matched in it. A freshly uploaded file takes a moment
before the server has read it; the page says when files are still being
read. **Open** downloads the device's files (only those not on this
computer yet; each is checked against its hash) and opens the first
boardview with its schematic. The device is saved on this computer too, so
it opens offline next time.

![A server's devices](screenshots/guide-server-devices.png)

![Searching inside boards and schematics](screenshots/guide-server-search.png)

**Uploading a device.** Open a board and its **Device…** window, check the
licence of each file, then under **Share on a server** pick the server,
**Private** (only you) or **Public** (everyone on the server), and click
**Upload**. Only files the server doesn't have yet are sent. Uploading the
same device again updates it.

**Sending a device for review.** On servers where your account may submit
but not publish, **Public** sends the device, its files and its notes and
readings to the moderators instead. The server's **Submissions** page shows
what you sent and its state: waiting, sent back (read the reviewer's
message, fix it and upload again), approved (it is public now, with you
credited) or rejected. **Withdraw** takes back one that is still waiting.

**Sending without an account.** Some public servers let anyone send boards
for review. Click **Continue as a guest** on the sign-in page; you can then
only use **Submissions** and **Account**. A guest has a few submissions
waiting at a time, and signing out ends the guest account, so keep FreeBV
signed in until your submission is reviewed.

**Syncing notes and readings.** On a server's **Account** page, tick **Keep
my notes and readings in sync with this server**. Every few minutes (or when
you click **Sync now**) the notes, reading sets and readings you changed go
to the server, and changes from your other computers come back, also for
boards you haven't opened on this computer yet. If you edit the same note
on two computers, the later edit wins; deleting something deletes it
everywhere. Synced records are private to your account. Photos on notes go
along when your account may upload files. The page shows how much of your
notes space is used.

![Notes sync on the Account page](screenshots/guide-notes-sync.png)

**Groups and sharing.** On a server's **Groups** page, make a group (for
example your shop), type the usernames of the people to add, and make
others managers if they should add people too. Then on the **Devices** page,
click **Share…** next to one of your devices and pick, per group, **Can
view** (members find, open and download it, even if it is private) or **Can
edit** (they can also change its details and files). Only you can change
who sees it or delete it. Leaving a group, or the owner deleting it, ends
the access at once.

![Groups on a server](screenshots/guide-server-groups.png)

**Finding servers.** **Browse servers…** in the Servers window shows public
servers from server lists: the official [FreeBV community list](https://github.com/MMorokk/FreeBV-servers) (add your server there by pull request), plus any list
you import by its git repository link (GitHub, GitLab, Codeberg, …) or a
link to its `servers.json`. Lists are signed; the first time FreeBV shows
the list's key, and refuses the list later if the key changes. Filter by
name, open licences only, or servers you can join, see how many devices and
contributors each has, open its community links, and click **Add** (the
listed certificate fingerprint is checked for you). To publish a list of
your own, see
[server lists](https://github.com/MMorokk/FreeBV_SRV/blob/main/docs/server-lists.md).

**Two-factor sign-in.** Under your account (the **Account** page), enter your password and click
**Set up…**, scan the QR code with an authenticator app (Aegis, 2FAS, Google
Authenticator, …) and enter the code it shows. Servers usually require it
for admin work.

### Running a server

![Reviewing a join request in the Admin window](screenshots/guide-server-admin.png)

Admins and moderators click **Admin…** under their account. The tabs show
only what your role allows:

- **Settings**: name, description, who can join (private, invite only,
  join requests reviewed, or open), rules, storage limits, the questions
  people answer when asking to join, community links (Discord, Matrix,
  a forum), submission limits, whether guests may send boards for review
  without an account (public servers), and a per-address request limit.
- **People**: change someone's role, suspend them, set a new password, or
  reset two-factor sign-in for someone who lost their phone. **Add a
  person** creates an account directly.
- **Roles**: what each role can do, and your own roles.
- **Invites**: create an invite for one or more people, copy it (it is shown
  only once) and send it to them.
- **Join requests**: read the answers, then **Approve** or **Decline**, with
  an optional message.
- **Submissions**: devices, files, notes and readings people sent for
  review. Open one to see its files (and whether the server could read
  them; **Open in FreeBV** opens a boardview or schematic to check it
  without saving the device), then **Approve** (it becomes a public device credited to the
  sender), **Send back** with a message, or **Reject**.

  ![Reviewing a submission](screenshots/guide-server-submissions.png)

- **Blocked files**: block a file by its hash so nobody can upload, submit
  or download it on this server, optionally taking it out of every device
  at once.
- **Storage**: where the server keeps files. To move them to another
  folder on the server or to an S3-compatible bucket (Hetzner, Backblaze
  B2, Cloudflare R2, …), fill in the place, click **Check**, then **Move
  files…**. The server copies and checks every file while it keeps
  working, then switches; **Cancel** leaves everything as it was. The old
  copies stay until you delete them.
- **Audit log**: who changed what, and when.

To set up a server of your own, see the
[FreeBV_SRV guides](https://github.com/MMorokk/FreeBV_SRV/tree/main/docs).

## AI help

**AI help** on the toolbar, **View > AI help** or **Ctrl+K** opens a panel
where you can ask Claude, an AI model made by Anthropic, about the open
board: what a net is for, what powers a chip, where to start on a board with
a missing rail. **Enter** sends your question; **Shift+Enter** starts a new
line.

![AI help: an answer with linked names, the parts Claude marked, and a walkthrough](screenshots/guide-ai-help.png)

AI help is off until you turn it on, and it uses your own Anthropic API
key, so usage is billed to your Anthropic account. Get a key at
[console.anthropic.com](https://console.anthropic.com/settings/keys), then
paste it under **Settings** in the panel. FreeBV keeps it in your system's
keychain (Keychain on a Mac, Credential Manager on Windows, the Secret
Service on Linux), never in its own files. Without a keychain the key is
kept until FreeBV closes. A key in the `ANTHROPIC_API_KEY` environment
variable is used when none is saved.

Claude looks at the board through FreeBV: it can read the board summary,
your selection, parts and nets (names, values, packages, connections) and
search names. What it reads is sent to Anthropic along with your question;
nothing is sent while AI help is off. It does not see schematics, your
notes or your readings. The panel folds the lookups it made into one line under each
answer; click it to see them.

The answer appears while Claude writes it. **Stop** ends it early:
the connection closes and what was already written stays in the chat.

**Photos.** Show Claude a burnt part, a chip marking or a scope screen:
press **Add photo…**, drop a picture on the window while the panel is open,
or paste one into the question box. Up to 4 photos (JPEG or PNG) go with
a question, 20 in one chat. FreeBV shrinks large photos and leaves out
their metadata (place, date, camera) before they are sent, and sends them
only when you press **Ask**. Photos make a chat cost more, because each
later question sends them again: a large photo counts as up to about 4,800
tokens every time. Claude can misread small or blurry markings, so check
them yourself. When a server pays, photos work if its admin allows them.

![A photo sent with a question, the answer still being written](screenshots/guide-ai-photo.png)

**Community notes.** If you are signed in to a FreeBV server, Claude can
search the repair notes that other people published there, for example to
see whether a fault is a known one. It says whose note it used and for which
device. These notes are written by strangers, so treat them as leads. Only
notes published for everyone are searched: your own notes, and notes on
private devices, are never searched or sent. Claude's search words and the
fingerprint of the open board file go to your servers, and the notes it
finds go to Anthropic. With your own key it asks every server you are signed
in to; when a server pays, only that one. Turn it off under **Settings** in
the panel (**Let Claude search community notes**). The server needs a
version that has this search.

**Names are links.** Every part or net name in an answer that is really on
the board is underlined: click it to select it and zoom to it. A name Claude
got wrong stays plain text.

**Claude can draw on the board.** It outlines parts, rings the pads of a net
or a single pin, with short labels, in colours by meaning: magenta for
"look here", red for suspect, green for checked, blue for related. The marks
stay while you work; **Clear marks** removes them. Their colour is **AI
help marks** in a custom board theme.

**Walkthroughs.** For a fault that needs several checks in order, Claude
starts a walkthrough: a card above the question box with one step at a time
(what to measure, in which meter mode, and the expected result), the step's
pin, part or net zoomed and marked on the board. Type what you measured if
you like, then press **As expected**, **Not as expected** or **Skip** to go
on; the dots show where you are, and you can go **Back** or click any dot.
**Send results to Claude** sends every step's result in one message, and
Claude says what to check next.

![A walkthrough on step 2, its pin marked on the board](screenshots/guide-ai-walkthrough.png)

Three models are offered in the picker at the top of the panel: **Claude
Sonnet 5.5** (the default: good answers at half the price of Opus),
**Claude Opus 5.5** for hard faults (the most thorough, slower, costs the
most) and **Claude Haiku 5.5** for quick lookups (fast and cheapest). The
panel shows the tokens used in this chat and an estimate of the cost at
list price. Every question resends the whole chat, so start a **New chat**
for a new topic; the panel reminds you when a chat gets long. **Jump to
latest** appears when you scroll back. **Turn off AI help** (under
**Settings** in the panel) stops it until you turn it on again.

Answers can be wrong. Check a suggestion before you act on it, and take
care around mains power, charged capacitors and batteries.

## Plugins

Plugins add panels, commands, board marks or new file formats. They run in
a sandbox: a plugin can only do what you tick on its install screen (read
the board, add a panel, connect to one named website, and so on), and you
can untick anything later in **File > Plugins…**. A plugin that misbehaves
is stopped and, after three faults, turned off.

Install signed plugins from a registry in **File > Plugins…**, or a
`.fbvp` file with **Install from file…**. FreeBV remembers each plugin's
signing key and refuses an update signed by another key or an older
version. Unsigned plugins load only in **developer mode** (a red banner
shows while it is on), from a folder on your computer. See
[PLUGINS.md](PLUGINS.md) to write one.

**Plugins from a server.** A server's page lists the plugins it runs
(server plugins that check uploads or submissions) and the FreeBV plugins it
offers or requires. **Review and install…** downloads one, checks it
against the server's list and shows the normal install screen; the server
can't tick anything for you. Plugins installed this way are removed when you
remove that server. Server admins manage plugins in **Admin > Plugins**.

## What is shown on the board

The **Layers** menu turns each kind of detail on or off, in groups:
**Copper and pads** (pins, pad shapes, drill holes, vias, test points…),
**Parts**, **Board** (outline, fill, photo, silkscreen), **Labels** (part
names and values, pin names and numbers, net names, measured values, diode values from the file) and
**Guides and overlays** (net lines, the pin colour legend, grid, side
label…). Presets at the top set them all at once: **Repair** (the
default), **Everything** and **Minimal**. When your choice matches none of
them, **Custom** is ticked. The **View** menu shows or hides the Inspector
(`Ctrl+Alt+I`), the minimap, the pin colour legend and the toolbar labels.

![A selected power rail with its copper pours lit on every layer](screenshots/guide-copper-pours.png)

Some files also hold the copper itself. **Copper tracks** and **Copper
pours** (filled areas) show it for the side you are looking at, and **Inner
layer tracks** adds what runs inside the board, with the buried vias that
never reach a surface. When you select a net, its tracks and pours light up
on every layer, even with these turned off. Pours are read from Altium and
Allegro boards.

## Themes and colours

![Themes](screenshots/guide-themes.png)

**View > Appearance** (or **Settings > Appearance**) picks **System**,
**Light** or **Dark** for the window; **System** follows your desktop and is
the default. **View > Board colours** picks the board's colours: **Follow
appearance**, **Dark**, **Light**, **Olive**, **Retro**, or **Custom** to
pick every colour yourself in **Settings > Appearance**.

**Text size** in **Settings > Appearance** scales all the text and controls
from 90% to 150%.

## Settings

Open Settings with **Ctrl+,**. The tabs along the top:

| Tab | What you can change |
|---|---|
| General | Which parts the `H` key hides, ground and NC pins, your name and email for repair jobs, the update check |
| Navigation | Zoom and pan steps, scroll gesture, what flipping turns around, the side shown on load, which parts count as net tracing links |
| Appearance | Light or dark, text size, toolbar labels, reduce motion, tooltip delay, board colours, photo opacity, the legend, when pin and net names appear, the minimap |
| Schematic | Where the schematic pane goes, and how it searches and draws |
| Keyboard | Every keyboard shortcut: click one and press a new key, or **Reset** it |
| Advanced | The meter file, file types, ASUS FZ and XZZ PCB keys (**Forget key**), frame rate limit |

Changes apply straight away and are kept between runs. **Restore
defaults…** at the bottom asks first, then puts every setting back (your
FZ and XZZ keys and the schematic chosen for each board are kept).

## Screenshots and export

- **F12** or **Ctrl+Print Screen** saves a PNG of the board view.
- **File > Export SVG…** saves the board as a vector drawing you can open
  in a browser or Inkscape.

## Where FreeBV keeps your data

See [Your data](INSTALL.md#your-data) in the install guide.
