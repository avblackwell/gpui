# Design Studio (GPUI)

A Qt Design Studio-style editor built on [GPUI](https://crates.io/crates/gpui) 0.3.

The window shows a sample scene from the shared document model:

- **Components** (left, a tab beside Assets below the Navigator): the library of built-in QML types, grouped like Qt Design Studio
  (Basic, Positioner, Layout, Controls, Containers, Views, Instancers). Type to search. Drag a
  component onto the canvas to add it inside the topmost container under the pointer, at the
  drop point; onto a navigator row to add it inside that item (or after it, if the item is not
  a container); or double-click it to add it to the selection. Each add is one undo step, and
  adds the module's `import` line (such as `import QtQuick.Layouts`) if the file lacks it.
- **Qt Quick Controls on the canvas**: buttons (Button, Delay, Round, Tool, Tab), Check Box,
  Radio Button, Switch, the delegates, Label, Text Field and Area, Slider, Range Slider,
  Dial, Progress Bar, Busy and Page Indicators, Spin Box, Combo Box (its `model`), Tumbler,
  Tab Bar (its buttons share its width, the current one marked), Tool Bar, Tool Separator,
  Frame, Group Box, Pane and Page draw as Qt shows them, at Qt's implicit sizes. The 2D
  view's style menu (Basic ▾) draws them in the Basic, Fusion, Material, Universal or
  Imagine style and saves the choice as `Style=` in the project's
  `qtquickcontrols2.conf`; Live Preview runs in the same style. Stack Layout and Swipe
  View show only their current page.
- **Containers and layouts**: Frame, Pane, Group Box (title above its frame), Page,
  Scroll View and Control keep their children inside their padding (12 by default, or
  `padding` and the side paddings), so `anchors.fill: parent` fills the content area; with
  no size they wrap their one child's implicit size, or what their children reach. A
  Studio Components Group is as big as its children reach. Grid Layout places children by
  `Layout.row` and `Layout.column`, spans `Layout.rowSpan` and `Layout.columnSpan` (a
  spanning child that fills makes the rows or columns it spans grow), and flows
  `GridLayout.TopToBottom`; layouts keep `Layout.margins` and the side margins around
  each child.
- **Studio Components shapes** (Components > Studio Components, from
  `QtQuick.Studio.Components`): Rectangle with per-corner radii and bevels, Border (each side
  can be left out), Ellipse, Triangle (with margins), Arc (a stroke, or an outlined band with
  round ends), Pie, and Flipable, which draws its first child or, turned past 90°, its
  second. Fill and stroke colours, stroke width, dashed strokes (`dashPattern`) and miter,
  bevel or round joins draw on the canvas. The Gradient section gives a shape Vertical,
  Horizontal, Radial or Conical gradients, written as Qt Quick Shapes `LinearGradient`,
  `RadialGradient` and `ConicalGradient` (adding `import QtQuick.Shapes`).
- **Navigator** (left): the item tree. Click to select (shift or ctrl/cmd to add), ↑ ↓ to reorder,
  ← moves the selection out of its parent and → into the item above it; drag rows onto
  the middle of another row to move them inside it, or onto its top or bottom edge to place
  them just before or after it (a line shows where they land). ▾ and ▸ fold and unfold an
  item's children; selecting a folded item elsewhere unfolds its parents and scrolls it into
  view. Hovering a row shows a preview of the item with its type and size. The ⋯ menu's display
  options colorize icons by kind, show reference nodes (a ↪ row under an item for each
  property that names another item, such as `anchors.centerIn: card`; click it to select
  that item), hide invisible items and reverse the order to list the topmost child first. Each row has ⇄ (export the item as a `property alias`
  of the component), ◉ (hide it on the canvas) and □ (lock it, so clicks on the canvas pass
  through it and its children). Right-click (or ⋯) for Arrange (Bring to Front, Bring
  Forward, Send Backward, Send to Back, Reverse), Isolate Selection (Shift+B: only the
  selection shows on the canvas) and Show All (Alt+B), and Jump to Code. Color tints each
  item's icon by kind. Hidden and locked items are saved in the file's Designer block
  (`D{i:N;locked:true}`, `invisible:true`, by depth-first item index), as Qt Design Studio
  does, so the QML stays plain for developers.
- **Assets** (left, the tab next to Components): the images, fonts, sounds, videos, shaders and other
  files in the open file's folder and its subfolders, grouped by folder (click a folder to
  fold it) with thumbnails, image sizes and font family names. Type in Filter to narrow the
  list. Drag an image onto the canvas or onto a Navigator row to make an Image there
  (sized to the picture); drag a font to make a Text set in that font. Double-click or
  "Add to scene" adds one to the root. + copies files into the project (images into
  `images/`, fonts into `fonts/`, and so on), as does dropping files from the system onto
  the view. The list follows changes on disk. Project fonts are loaded so the canvas shows
  them; to use them when running the QML on its own, load them with a `FontLoader`.
- **2D canvas** (center): the design surface, drawn as Qt would show it (see below). Click to
  select, drag to move, Escape cancels a drag. The selected item shows markers: drag one to
  resize (Alt resizes from the center, Shift keeps the aspect ratio), or drag just outside
  a corner to rotate (Shift snaps to 5°, Alt to 45°). Rotated items, and everything in
  them, are drawn turned, as Qt draws them. With **Snap** on, moves and resizes snap to the
  parent's edges, center and 10 px padding and to the siblings' edges, centers and 10 px
  spacing, and show the lines they snap to; hold Ctrl/Cmd to drag without snapping.
  **Bounds** outlines every item. **Size** previews the root at another width and height
  without changing the file. The swatches set the working area's color. Zoom with − and +,
  the percentage list, **Fit** and **Fit selection**, Ctrl/Cmd with the wheel (at the
  pointer) or Ctrl/Cmd = − 0 (fit) 1 (100%) 2 (fit selection); the wheel or the middle
  button pans.
- **States** (bottom of center): a card for the base state and each named state. Click a
  card to edit in that state; edits are stored as that state's changes. Each card renames
  the state, sets its `when` condition, picks the state it extends (it inherits that
  state's changes, shown in light blue in Properties), marks the default state with ☆
  (written as `state:` on the root), moves it earlier or later, clones it or deletes it.
  "+ State" adds one.
- **Transitions** (next tab): the transitions between states. Pick the states each one goes
  from and to; each animated property is a bar. Drag a bar to change its delay, drag its
  ends to change its duration (snapping to 10 ms), and set the selected bar's delay,
  duration and easing below. "+ Changed properties" adds a bar for every property the
  states change; new transitions start with them. − and + zoom the time ruler.
- **Timeline** (next tab): keyframe animation. Pick or add a timeline; the toolbar jumps to
  the start, the previous or next keyframe and the end, takes a frame number, and plays (▶ or
  Space while the Timeline has focus). Click or drag the ruler to move the playhead; the
  canvas and Properties show the animated values there. Each animated property is a track
  grouped under its item: drag a keyframe to move it, click it to set its value, frame and
  easing below, Delete removes it. Per item, Copy and Paste move all its keyframes to another
  item and ✕ deletes them; the swatch on a track changes its color. **● Rec** turns on record
  mode: changing a property in the base state (typing, scrubbing or dragging on the canvas)
  writes a keyframe at the playhead. A property the timeline already animates (orange in
  Properties) always edits its keyframe. ◇ next to any property inserts a keyframe with its
  current value. **Settings** edit the start and end frames, whether the timeline is enabled,
  a binding that drives the current frame (such as `slider.value`), the timeline animations
  (from, to, duration, loops, ping-pong, run at start, state to go to when finished, ▶
  Preview), and what each state does with the timeline (run an animation or hold a frame).
  "Edit curve…" on a keyframe opens the easing editor.
- **Curves** (next tab): the animated properties as value-over-time curves. Pick tracks on
  the left (shift adds more), pin one to keep it shown, lock one so it can't be edited.
  Drag a keyframe to change its frame and value; double-click a curve to add a keyframe.
  The toolbar sets the easing into the selected keyframe: Linear, Step or Spline. A spline
  shows handles you can drag; Unify handles makes them line up. Delete removes the keyframe.
- **Easing editor** ("Easing editor…" in Curves, "Edit curve…" in Timeline and Transitions):
  pick one of Qt's presets or draw your own curve. Drag points and handles, double-click to
  add a point, Delete point and Smooth point. Save a curve by name to reuse it (saved in
  `~/.config/design-studio/easing-curves.txt`), paste or copy it as text (`Easing.OutBack`
  or a `bezierCurve` list), and ▶ Preview it at a chosen duration before you apply it.
- **Connections** (next tab): what the design does, in three tabs. **Connections** lists every
  signal connection (`Connections` objects) as target, signal and action; + Connection adds
  one on the selected item. Select one to pick its target and signal and build its action:
  Call Function, Assign, Change State, Set Property or Print Message, optionally under a
  condition (AND/OR of EQUAL, NOT EQUAL, GREATER, LESS comparisons) with an else. Handlers
  with more than that are edited as code (⏎ marks a new line). **Bindings** lists the
  selected item's bound properties: type an expression or pick "From item" to bind to
  another item's property; ✕ removes the binding. Bindings the editor keeps as text, such
  as anchors, are listed read-only. **Properties** adds, renames, retypes and sets the
  selected item's custom properties (`property real speed: 1.5`). Bound values update live
  on the canvas.
- **Code** (a tab beside 2D; drag it beside the canvas for a split view): the scene as QML, kept in step
  with the design both ways. Design edits rewrite the text; typing in the code applies to the
  design once it parses, as one undoable "Edit code" step, and keeps your formatting and
  comments. A syntax error is marked in the text (red bar, wavy underline) and named above
  it, and the design stays as it was until the code is fixed; if the design changes in the
  meantime, "Use design" drops the code edits. The editor has line numbers, QML
  highlighting, auto-indent, Tab / Shift-Tab, ctrl/cmd-/ comments, ctrl-Space completion
  (types, the properties and signal handlers of the object you are in, ids and their
  properties after a dot, `Qt.` functions, snippets), Find (ctrl/cmd-F, F3), Replace
  (ctrl/cmd-H), Rename (F2: renames a name everywhere outside strings and comments) and
  Reformat (ctrl/cmd-shift-I). Moving the cursor into an object selects its item; **F4**
  (Jump to Code) shows the selected item's code. For `.ui.qml` files, the UI file rules
  are checked as you type (no functions, JavaScript blocks, signal handlers or `.js`
  imports, and states only on the root) and listed below the code; click one to go there.
- **Play** (▶ Play in the 2D view's header): runs the design right on the canvas, with no
  Qt installed, on the desktop and in the browser build. Clicks go to the design's
  MouseAreas and buttons instead of selecting: their handlers (`onClicked: ...`,
  `Connections`), the file's `function`s and `signal`s, `Component.onCompleted`,
  `onXChanged` handlers, `Timer`s, imported `.js` files, `Qt.binding`, `Qt.callLater` and
  states' `when` conditions run in an embedded JavaScript engine (the `runtime` crate), and
  what they change shows at once. A value a handler writes breaks that property's binding,
  as in Qt; bindings that call the file's functions run again when what they read changes.
  Buttons set `pressed` while held, and check boxes, switches, radio and tab buttons
  toggle `checked`. Hover works too: a MouseArea with `hoverEnabled` gets `containsMouse`,
  `entered` and `exited`, and buttons get `hovered`. Pressed and hovered areas get
  `mouseX`, `mouseY` and `positionChanged`, and a MouseArea's `drag.target` drags that
  item (within `drag.axis` and the `drag` minimums and maximums; a drag is not a click).
  The wheel goes to a MouseArea's `onWheel`, or scrolls a Flickable, ListView or GridView
  within its content. Keys go to the item with `focus` (or the last one
  `forceActiveFocus()` was called on): `Keys.onPressed`, `Keys.onReleased` and the single
  keys' handlers (`Keys.onReturnPressed`, `Keys.onLeftPressed` and so on), passing to its
  parents until one accepts the event. Handlers written as functions
  (`onPressed: (event) => { ... }`) are called with the signal's arguments.
  `console.log` and errors go to the Output view. Editing the design starts it again;
  ■ Design goes back to editing. The file is never changed. Things move too: a state
  change plays its transition from where things are shown (a reversed one turns back
  from mid-way); animation objects run when `running` or `start()` says (Number, Color,
  Property and Rotation animations, Sequential and Parallel groups, pauses,
  `PropertyAction` and `ScriptAction`, with `loops` and `started`, `stopped` and
  `finished`); `NumberAnimation on x { ... }` runs from the start; `Behavior on x`
  animates each change code makes; and a timeline plays its running animation, goes to
  its finished state, does what each state asks of it, or follows a bound
  `currentFrame`. Controls work too: sliders, range sliders and dials follow the
  pointer (with `stepSize` and `snapMode`, signalling `moved`); spin boxes step from
  their ends; checkable buttons toggle, while radio buttons and tabs check themselves
  and uncheck their siblings, and a tab sets its bar's `currentIndex`; a ComboBox opens
  its list and picks (`activated`); a Tumbler turns with the wheel or a click; and text
  fields and areas take focus and typing, with a cursor, Backspace, Delete, the arrows,
  Home and End, and `accepted` on Return; Shift with the arrows, Home and End, a drag,
  and Ctrl/Cmd-A select, Ctrl/Cmd-C, X and V copy, cut and paste, and typing replaces
  the selection (`selectedText`, `selectionStart`, `selectionEnd`, and `selectAll()`,
  `select()`, `insert()` and `remove()` from code). `ListModel` changes from code (`append`,
  `insert`, `remove`, `set`, `setProperty`, `move`, `clear`) show in the views that use
  it. Popups, Dialogs, Menus and Drawers open and close: `open()`, `close()`,
  `accept()`, `reject()`, `Menu.popup()` (where the pointer was), with `opened`,
  `closed`, `accepted` and `rejected`; a menu item signals `triggered` and closes its
  menu; a press outside or Escape closes the popup on top, as `closePolicy` allows; a
  Drawer fills its `edge`. Code can use QML's helpers: `qsTr` and `"%1".arg()`,
  `Qt.formatDate`, `formatTime` and `formatDateTime` with Qt's formats, `Qt.darker`,
  `lighter`, `tint`, `alpha` and `colorEqual`, `Qt.locale()` and the locale forms of
  `toLocaleString`. The parts of a design made while it runs run too: each row of a
  ListView, GridView, PathView or Repeater, with `index`, `model`, `modelData`, its
  roles and `ListView.isCurrentItem` (so `onClicked: list.currentIndex = index` or
  `fruits.remove(index)` in a delegate works); what a Loader loads (`item`, `loaded`);
  a StackView's pages (`push`, `pop`, `replace`, `clear`, `depth`, `currentItem`, with
  a file, a `Component`'s id or the inline `initialItem`); the inside of a project
  component, whose signals reach the instance's handlers; and objects made from code
  with `Component.createObject(parent, { ... })`, `Qt.createComponent(url)` and
  `Qt.createQmlObject(text, parent)`, until `destroy()`. Not yet: a StackView pushing
  an item already in the file, and transitions between pages.
- **Live preview** (toolbar, Alt-P): runs the scene in its own window with the Design
  Player (no Qt), and starts it again whenever the design or the code changes. What it
  prints goes to Output. While the Performance view records, it runs in Qt's QML runtime
  instead, whose frame timing that view measures: `$QML_RUNTIME` if set, else the first of
  `qml6`, `qml`, `qmlscene6` and `qmlscene` on the `PATH`.
- **Run Project** (Ctrl-R): runs the project's `mainFile` from its saved files in the
  Design Player's window; Ctrl-R again closes it.
- **Export for Design Player** (File): packs the project, as saved, into one
  `.qmlbundle` file: its `.qml` files, components, scripts and images. The Design Player
  runs it anywhere, with no Qt and no project folder.
- **Properties** (right): properties of the selected item, generated from its type. Type a value
  and press Enter, drag a number's label to scrub it, ↺ resets a value. **Anchors** anchors
  each side (top, bottom, left, right, centers, baseline) to the parent or a sibling: click a
  side to turn it on, pick its target from the menu and click its line to cycle it. A new
  anchor gets the margin that keeps the item where it is; type a margin or offset beside it,
  or a shared Margins. Fill and Center fill or center the item in the chosen target, and Reset
  removes every anchor and keeps the item where the anchors put it. Items inside a
  positioner or layout cannot be anchored. With **several items selected**, Properties edits
  the properties they all have (values that differ show "Mixed"; one edit sets them all, as
  one undo step), and **Align and distribute** lines them up by edges or centers (to the
  selection, the root or the first selected item) and spreads them evenly by edges, centers
  or equal gaps (type a spacing for a fixed gap). Items placed by anchors or a positioner
  stay where they are, with a note in the status bar.
- **Welcome and projects**: started without a file, the editor shows the **Welcome** page
  (Ctrl+1; Ctrl+2 or the Welcome button goes back) with recent projects and examples.
  **New Project** (Ctrl+Shift+N) creates a project from a preset (Empty, Scroll, Stack, Swipe
  or Launcher) in Qt Design Studio's layout: `Name.qmlproject`, `content/App.qml`,
  `content/Screen01.ui.qml`, `imports/Name/Constants.qml` with `qmldir`, and folders for
  images and fonts. It opens on Screen01. **New File** (Ctrl+Alt+N) adds a Qt Quick file, UI
  form, custom button, list model or JavaScript file to the project's `content` folder.
  Opening a `.qmlproject` opens its main screen. A file that is larger than the view opens
  zoomed to fit.
- **Several open files**: New and Open add a file next to the ones already open, and
  Ctrl+W closes the current one (asking to save it first). Each file keeps its own undo
  history, editing state and selection while you work on another. **Open Documents** lists
  the open files (● marks unsaved changes; × closes one), **Projects** shows the open file's
  project as a tree (the folder holding its `.qmlproject`, or the file's own folder), and
  **File System** browses any folder. Clicking a QML file in either opens it. Quitting asks
  about each file with unsaved changes.
- **Design Tokens** (experimental in Qt Design Studio): collections of color, number,
  string and flag variables with a value per mode (theme). Add collections, modes and
  variables in the Design Tokens view, type values (or another variable's path), and click a
  mode to make it active; the canvas follows at once. In Properties, ⋯ › Bind to Design Token
  binds a property to `Collection.colors.name` and imports `Generated.DesignSystem`. Tokens
  are kept in the project's `Generated/DesignSystem` folder: `tokens.json`, plus a generated
  `qmldir` and a QML singleton per collection whose `currentTheme` picks the mode.
- **Data models and views**: List View, Grid View and Path View draw their `delegate` once
  per model row on the canvas, with the row's roles (`name`, `index`, `model.cost`,
  `modelData`) in scope. Models can be a `ListModel` item, an inline `model: ListModel { ... }`,
  a number or an array. A new view from Components starts with a sample model and
  delegate, as in Qt Design Studio. Path View places delegates around an ellipse as a
  stand-in for its path, and Repeater delegates are not drawn yet.
- **List Model editor**: Edit List Model (Navigator's context menu, or the List Model
  section in Properties) shows a model as a grid with one row per element and one column
  per role. Add, remove and move rows and columns, rename roles, and apply the result as
  one undo step. Text is saved as a string, and numbers and `true`/`false` as they are.
- **Placeholder and simulated data**: so a design renders without its backend, the
  canvas reads `dummydata/<name>.qml` beside the file or at the project root (a ListModel
  there is what a view's `model: <name>` shows; another object's properties read as
  `<name>.prop`), `dummydata/context/<file>.qml` (a `DummyContextObject` whose `parent`
  gives the root's `parent.width` and `parent.height`), and every QML singleton a project
  `qmldir` lists (`Values.speed`, and its enums as `Constants.Layout.Desktop`; a
  singleton's properties may read later ones and other singletons). It reloads on opening a file and after each save. New
  File offers Placeholder Data and Data Singleton templates; the singleton is added to
  its folder's `qmldir`.
- **Logic helpers** (Components › Logic Helpers, from `QtQuick.Studio.LogicHelper`): And,
  Or and Not operators, Bidirectional Binding, and the Min Max, Range and String mappers.
  They are non-visual objects: Navigator lists them, the canvas does not draw them, and
  Properties shows their inputs plus a read-only Output section. Bind to their outputs
  (`and1.output`, `mapper.text`) and the canvas follows as inputs change.
- **Menu bar**: File, Edit, View and Help menus above the toolbar list every editor
  command with its shortcut; pointing at another menu while one is open switches to it.
  Ctrl+Alt+M hides and shows the bar. Help has the Qt Design Studio manual, a list of all
  keyboard shortcuts (including those inside a view) and About. On macOS the same menus
  go to the system menu bar.
- **Issues and Output**: the Issues view lists the open file's problems: code that does
  not parse, UI file rules it breaks, bindings that read names nothing defines, objects
  the editor keeps as code (except popups, dialogs, menus, tooltips and input handlers,
  which draw nothing until used), and images whose file is missing. Click one to select its item
  or show its line in Code; the status bar counts errors and warnings and opens the view.
  The Output view shows what the live preview prints (standard error in red) and every
  message from the status bar.
- **QML debugger** (Debug menu, Debugger view): click a line number in Code (or press
  F9) to set a breakpoint, then F5 runs the open file in the QML runtime with its
  JavaScript debugger. When it stops, Code shows the line, and the view lists the call
  stack (click a frame to see its variables), the local variables and the breakpoints;
  type an expression to evaluate it in the selected frame. F5 continues, F10 steps over,
  F11 steps into, Shift+F11 steps out and Shift+F5 stops. The runtime must be built with
  QML debugging (Qt's `qml` tool is).
- **Performance**: the Performance view's Record runs the live preview with Qt's frame
  timing and shows frames a second, average and worst frame time, frames over the 60 fps
  budget and a chart of recent frames split into polish, sync, render and swap.
- **Interaction**: Mouse Area lists its buttons, cursor shape, press-and-hold interval
  and drag settings (target, axis, threshold); Focus Scope has Focus on Tab; Flickable
  has its content size and position, direction, bounds behavior and flick tuning. Setting
  a Flickable's Content X or Y scrolls its content on the canvas. Values with their own
  qualifier, such as `Qt.PointingHandCursor` or `Qt.LeftButton | Qt.RightButton`, read
  and save as written.
- **State groups**: the bar above the States view switches between the root's own
  states (Default) and each `StateGroup`, an independent set of states with its own
  transitions. + Group adds one; Delete Group removes it with its states and transitions.
  States, the Transitions view and the toolbar's state chips follow the shown group, and
  a group's ☆ sets its `state` property. Groups may reuse state names from other groups.
- **Animation components**: the library's Animation group adds Property, Number, Color
  and Rotation animations, Sequential and Parallel groups (which hold other animations),
  Pause, Property Action and Script Action. They are non-visual items: Navigator lists
  them and Properties edits running, loops, target and property, from and to, duration
  and the easing curve. Their started, stopped and finished signals are available in
  Connections, and they run in Live Preview.
- **Context help** (F1, Help › Context Help): opens the Qt documentation for the
  property under the pointer in Properties (its entry on the type's page, or on Item's
  page for x, width, anchors and the like), the type name at the cursor in Code, or the
  selected item's type. With nothing in focus it opens the Qt Design Studio manual.
- **Preferences** (Edit › Preferences, Ctrl+,): a dark or light theme, the interface
  scale (90% to 150%), the snapping gaps from the parent's edges and between siblings, and
  whether the menu bar and the Welcome page show at startup. Changes apply at once and are
  saved to `settings.json` next to `workspaces.json`.
- **Translations**: the Translations view lists the open file's strings marked with
  `qsTr("…")` or `qsTrId("…")`, with a field per language. Add languages by code (`fi`,
  `pt_BR`), click a language under Preview to show it on the canvas, Import or Export
  translation JSON (Qt Design Studio's `translatables` format), and Generate `.ts` files
  (`i18n/qml_<language>.ts`, one context per QML file in the project) for Qt Linguist and
  `lrelease`. Run test outlines each string on the canvas in green, red (a translation is
  missing) or orange (a translation is wider than its Text item), and writes
  `translation_report_<file>.json` to the project folder. In Properties, ⋯ › Mark for
  Translation wraps a text in `qsTr`. Translations are kept in `i18n/translations.json`.
- **Value editors** (Properties): the color swatch opens a color picker with a
  saturation and value square, hue and alpha bars, a hex field, standard swatches and the
  colors you used last. Choices such as Fill mode open a list. Image sources and
  `font.family` have a ▾ list of the project's images and fonts (and Browse… to import one,
  or the system fonts). The ⋯ beside each property sets or edits a binding, resets the
  property, inserts a keyframe, or exports it as a property alias on the root item. A bound
  property shows ƒ, and typing an expression into it changes the binding.
- **Gradients** (Properties, Rectangle): Add Gradient fades the color to a darker shade,
  and Presets offers ready-made ones. Switch between vertical and horizontal, click the bar to
  add a stop with the color the gradient has there, drag a stop to move it, type its position
  and click its color to open the color picker. A gradient you have not changed is written
  back as it was; one you change is written as a `Gradient` with one `GradientStop` per line.
  The canvas draws any number of stops.
- **No effects**: the editor offers no effects (drop and inner shadows, blurs, glow,
  colorize, masks, `MultiEffect` or the Effect Composer), since designs run without Qt and
  should look the same in the editor as when played. Files that already use them still open
  and save unchanged: a `DesignEffect` inside an item is kept as written but not drawn, and a
  `MultiEffect` is an ordinary item whose properties show as plain values.
- **Annotations**: Add Annotation in Properties (or Edit Annotation in the Navigator's menu)
  gives an item a name and review comments, each with a title, author and text (⏎ marks a
  new line). Edit File Annotation comments on the whole file and sets its review status
  (In Progress, In Review, Done), shown in the status bar. Annotated items show ✎ and their
  comment count in the Navigator. Annotations are saved in the file's Designer block in Qt
  Design Studio's format (`customId`, `annotation`, `globalAnnotation`,
  `globalAnnotationStatus`).
- **Toolbar**: new, open and save, undo and redo, add and delete items, Live preview, the
  workspace picker, Views and Lock, and pick the state being edited (base or a
  named state such as `pressed`).

## Docking and workspaces

Every view (Navigator, Assets, 2D, Code, Properties, States, Transitions, Timeline, Curves,
Connections) sits in a tab of a dock group. Drag a tab onto another group's tabs to join
them, onto the middle of a group to add it as a tab, or onto the edge of a group to dock it
beside it; while dragging, empty areas show a "Dock left / right / below" strip. ↗ floats a
view above the window (drag its title bar to move it, the corner to resize it, Dock to put it
back), ✕ closes it, and **Views ▾** in the toolbar opens and closes views. Drag the lines
between areas and groups to resize them.

**Workspace ▾** switches between layouts: Design, Animation, Code and Basic are built in, and
Manage… opens the Workspace Manager to create, clone, rename, delete, reset, import and export
your own (as JSON). Layout changes are saved into the current workspace as you make them, and
the last workspace opens at the next start. **Lock** keeps every view in place. Workspaces
are kept in `~/.config/design-studio/workspaces.json`.

Every edit is undoable (ctrl/cmd-Z, ctrl/cmd-shift-Z). While a property field has focus, undo
first undoes your typing in that field.

## Files

Scenes are saved as QML. The editor opens `.qml` and Qt Design Studio's `.ui.qml` files and
saves `.qml`, so the files open in Qt Creator and run in Qt.

- **New** (ctrl/cmd-N), **Open** (ctrl/cmd-O), **Save** (ctrl/cmd-S), **Save As**
  (ctrl/cmd-shift-S). `cargo run -p studio -- path/to/file.qml` opens a file at start.
- The editor edits items of the types in the Components library (from QtQuick, Qt Quick
  Layouts and Qt Quick Controls) and of the project's own components: the `.qml` and
  `.ui.qml` files beside the file (`Card.ui.qml` is used as `Card`), and those of the
  project modules it imports, as a Qt Design Studio project keeps them (`import MyProject`
  with `Card 1.0 Card.ui.qml` in `MyProject/qmldir`), and inline components
  (`component Badge: Rectangle { ... }`). A file also uses the components its own module
  lists (`Display 1.0 content/Display.qml` in the `qmldir` beside it), a CMake module's
  `QML_FILES` (subfolders included), and modules in sibling folders of a CMake project.
  Style modules (`import QtQuick.Controls.Fusion as Fusion`) give the same controls, and
  a component whose root is a `QtObject` is kept as code without a warning. A Loader draws what it loads: its
  `sourceComponent: Type { ... }` or the file its `source` names. Their `id`, literal property values, bindings as text,
  the root's `states` (with `when` and `extend`), default `state` and `transitions`, and its
  `Timeline` objects (QtQuick.Timeline: keyframe groups, timeline animations and the
  `PropertyChanges` that bind them to states).
  Everything else in the file (imports, comments, signal handlers, functions, unknown
  properties, objects of other types) is kept as text and written back in place.
- Transitions are read from `PropertyAnimation`, `NumberAnimation` and `ColorAnimation`,
  nested in any `ParallelAnimation` and `SequentialAnimation` with `PauseAnimation`s, and
  written in Qt Design Studio's form. A transition you have not changed is written back
  exactly as it was read, and so is a state. The same goes for timelines; saving a new timeline adds
  `import QtQuick.Timeline 1.0` if the file lacks it.
- Saving keeps each item's members in the order they were read, and unchanged values keep
  their original text, so an edit changes only the lines it touches. Edited and new
  members are written with 4-space indents, one member per line. Everything you have not
  edited is written back exactly as it was read: members written together
  (`width: 160; height: 90`), group blocks (`font { bold: true }`), trailing `;`,
  `id : x`, comments wherever they sit, objects on one line or with members on their
  brace lines, odd indentation and a lone `states: State { ... }`. An unedited file saves
  byte for byte.
- The window title and status bar show the file name, with `*` / "(modified)" when there are
  unsaved changes. Undoing back to the saved content makes it clean again; selecting items or
  switching the edited state never does.
- New, Open and closing the window ask to save unsaved changes first.
- Saving keeps the undo history; opening a file starts a fresh one. Files are written to a
  temporary file and renamed into place, so a failed save never leaves a half-written scene.
- A root that leaves its size to its parent (a `.ui.qml` form whose content is anchored to
  its edges, or one that would be empty) is shown at 640 x 480 on the canvas. Nothing is
  written to the file.
- A file whose root is a `Window` or `ApplicationWindow` (a project's `App.qml`, or a
  hand-written app) opens with its content drawn on the window's `color`. An
  `ApplicationWindow`'s `menuBar` and `header`, and a `Page`'s `header`, are drawn across
  the top and their `footer` across the bottom, with the content filling the space between.
  The bars are written back as they were and are edited in the code view. So are a
  control's own `background: Rectangle { ... }` and `contentItem: Text { ... }`, which are
  drawn in place of the style's look (the background across the control, the content item
  inside its paddings) and size templates that read `implicitBackgroundWidth` and the like.
  A StackView's `initialItem: Page { ... }` is drawn across the StackView.
  A file whose root is a `Dialog`, `Popup`, `Menu`, `Drawer` or `ToolTip` opens and is drawn
  as an open popup; a popup inside another object, or an instance of a component whose
  root is a popup (`UrlPopup { }`), is kept as written text, since it only shows when
  opened. `import "content"` makes that folder's files usable as components.
- Opening a file with a syntax error, a duplicate or invalid `id`, or a root object of a
  type the editor does not know shows why in the status bar and leaves the current scene
  alone.
  States and transitions the editor cannot edit yet (such as `AnchorChanges` or a
  `ScriptAction`) open as text, with a note in the status bar. So does a default `state`
  set by a binding, which then cannot be changed from the States view.

## The canvas

The canvas evaluates the scene the way QtQuick does, so a file looks the same here as when it
runs:

- **Items**: Rectangle (color, gradient, border, radius), Text (font family, size, bold, italic,
  color, horizontal and vertical alignment, wrapping, eliding), Image (`source` relative to the
  file, found with an image suffix when it has none, as Qt does; fill modes), Item, and simple stand-ins for Button and TextField.
- **Opacity, visibility and clipping** apply to whole subtrees, and children paint in `z` order.
- **Bindings** are evaluated for a small JavaScript subset: literals, `qsTr()` and friends,
  `"%1".arg()`, ids and property references (`parent.width`, `root.busy`, custom `property`
  declarations), arithmetic, comparisons, `&&` `||` `?:`, color names, `Qt.rgba()`,
  `Qt.lighter()`/`darker()`, `Math.*` and `palette` roles (the Basic style's colors unless
  the file sets them). Functions from the file's imported scripts
  (`Logic.label(3)` with `import "logic.js" as Logic`) run in a JavaScript engine and show
  what they return; each script is run again when it changes. Anything else evaluates to
  the type's default, and binding loops are cut.
- **Geometry** follows anchors (`fill`, `centerIn`, edges, centers, margins and offsets),
  positioners (`Row`, `Column`, `Grid`, and `Flow`, which wraps at its width) and layouts (`RowLayout`, `ColumnLayout`, `GridLayout`
  with `Layout.fillWidth`, preferred, minimum and maximum sizes, and alignment). Text and
  positioners without a size take their content's size, and a declared `implicitWidth`
  or `implicitHeight` wins over a control's own. A `LayoutItemProxy` in a shown layout
  places its `target` there, for responsive layouts. A component instance that passes
  its component's properties (`isPortraitMode: true`), or only its width or height, is
  sized by running the component with them, so a list `width: column.width` gets the
  height its rows give it at that width.
- The active state's overrides are used, so switching states shows that state.

Anchors, `Layout.*` and gradients are read from the file and drawn, but cannot be edited in the
property editor yet. Dragging an item that a layout or anchors place changes its `x`/`y` but
not where it is drawn, as in Qt. `examples/dashboard/dashboard.qml` shows most of the above.

## Running

```sh
cargo run -p studio
```

Installers for macOS, Windows and Linux, and the browser version, are built by the Package
workflow; see [crates/studio/packaging/README.md](crates/studio/packaging/README.md).

### The Design Player

The `player` crate runs designs with no Qt, on the desktop and in the browser. Studio's
Play mode, Run Project and Live Preview use it too.

```sh
cargo run -p player -- path/to/Main.qml          # or a .qmlproject, or a .qmlbundle
crates/player/web/build.sh target/web-player     # the browser version
cp MyApp.qmlbundle target/web-player/design.qmlbundle
python3 -m http.server -d target/web-player 8000 # then open http://localhost:8000
```

The browser player runs `design.qmlbundle` beside its page, or the bundle that
`?design=<url>` names. The installers include `design-player`, and the browser build puts
the player at `player/`.

Requires a recent stable Rust toolchain (tested with 1.100; gpui 0.3 does not build on 1.97).

On Linux you also need a Vulkan driver and the xkbcommon / Wayland dev packages, e.g. on Debian/Ubuntu:

```sh
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev mesa-vulkan-drivers
```

## Layout

```
crates/scene/src/          the document model, no GPUI dependency
  document.rs      SceneDocument, Item, State, resolve()
  transition.rs    Transition, Animation, Easing
  timeline.rs      Timeline, KeyframeGroup, Keyframe, TimelineAnimation, interpolation
  annotation.rs    annotations, comments and the review status
  effect.rs        design effects, read and written back but not drawn or edited
  logic.rs         custom properties, connections, and the actions and conditions of handlers
  logic_helper.rs  the QtQuick.Studio.LogicHelper types and what their outputs compute
  list_model.rs    list model elements and roles, and the views that show them
  placeholder.rs   reading dummydata, context and singleton files
  easing.rs        Qt's named easing curves and bezier curves; the editable curve model
  op.rs            Op (each returns its inverse), transactions, change sets
  history.rs       undo/redo stacks with coalescing, gestures, and the saved position
  types.rs         TypeRegistry: built-in types, their properties and defaults
  value.rs         PropValue, PropKind, parsing and display
  eval/            Evaluator: bindings (expr.rs), anchors and layouts (layout.rs), colors
  qml/             the .qml format: parser, reader and writer
  sample.rs        the sample "Screen01" scene

crates/studio/src/
  main.rs          opens the window
  workspace.rs     root view: toolbar, docked panels, status bar; handles undo and redo
  document.rs      the Document entity: wraps the scene, emits DocEvent::Changed
  selection.rs     the shared Selection entity
  commands.rs      add, delete and reorder items; add the item an asset makes
  assets.rs        scanning the project's assets, image sizes, font names, importing files
  logic_commands.rs  edit connections, bindings and custom properties
  layout_commands.rs  anchors and margins; align and distribute
  snap.rs          snapping lines, resizing from markers and rotation angles for the canvas
  state_commands.rs  add, clone, edit and delete states; add and edit transitions
  timeline_commands.rs  add and edit timelines, insert, copy and paste keyframes
  files.rs         new, open, close, save and save as, and the "save changes?" prompts
  design_tokens.rs design token collections: model, generated QML, the project's token store
  translations.rs  translation model: JSON, .ts files, language preview, the test
  placeholder.rs   loads the open file's placeholder and simulated data for the canvas
  templates.rs     project presets and file templates, and writing them to disk
  new_dialog.rs    the New Project and New File dialogs
  welcome.rs       the Welcome page; recent.rs keeps its recent projects
  actions.rs       editor actions and key bindings
  menu_bar.rs      the File, Edit, View and Help menus
  text_field.rs    single-line text field with its own typing undo
  render.rs        draws the evaluated scene as GPUI elements; text measuring
  theme.rs         shared colors and sizes
  graph.rs         drawing helpers for the curve graphs
  easing_editor.rs the easing curve editor dialog and the saved curves
  annotation_editor.rs  the Annotation Editor dialog for items and the file
  list_model_editor.rs  the List Model editor dialog
  color_picker.rs  the color picker popup for color properties and gradient stops
  gradient_editor.rs  the Gradient section of Properties: stops bar, presets, orientation
  dock/            docking: the layout model (layout.rs), saved workspaces (workspaces.rs) and
                   the dock host with tabs, drag and drop, splitters, floating views and the
                   Workspace Manager (host.rs)
  code/            the Code view: text buffer, QML highlighting, the editor element, completion,
                   UI file rules, live preview, and syncing with the design (view.rs)
  panels/          components, navigator, assets, canvas, properties, states, transitions, timeline, curves,
                   connections, files (Projects, File System, Open Documents), tokens,
                   translations
```

## Tests

```sh
cargo test --workspace
```

`crates/scene/tests/eval.rs` checks bindings, anchors, positioners and layouts on small QML
files. `crates/scene/tests/undo.rs` applies random op sequences, undoes them all and checks the
document matches the start, then redoes them all and checks it matches the end.
