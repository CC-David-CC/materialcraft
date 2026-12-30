# Keyboard shortcuts

Open **Edit → Preferences → Shortcuts → Application shortcuts**. Search by name, category or key,
then select the pencil beside the shortcut you want to replace. Select **+** to add
another shortcut to that action. Each alternative has its own pencil. Escape cancels
recording. Use **×** to remove an alternative. To clear any shortcut, select its pencil and press Backspace or Delete. Reset restores all
defaults for that action. Apply keeps the window
open, OK saves and closes, and Cancel drops pending edits. Application shortcuts include
Explorer commands and the editing and navigation keys shared across graphs.
Application shortcuts are suspended while Preferences is open.

**Node creation shortcuts** has three independent lists, following [Adobe’s graph shortcut settings](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/workspace/preferences/preferences-window#shortcuts).
Creation shortcuts start unassigned. Use the same key in each list to add different nodes
at the pointer. Within one list, assigning a key to a different node moves the binding.
The clear button affects only the current graph type.

- **Compositing graph** includes material nodes and available library graphs.
- **Function graph** includes operations and library functions. Standalone functions,
  both processors and parameter graphs share this list. Each editor checks which
  operations its function supports.
- **FX-Map graph** includes Quadrant, Switch and Iterate. All three lists also offer
  shared graph items such as comments and reroute nodes.

**Mouse** groups actions by Navigation, Graph and 3D View. Press the button you want
to use while holding up to two keys. LMB, RMB and MMB stand for the left, right and
middle mouse buttons. For example, hold Shift and press LMB to record Shift+LMB.
A shortcut can contain up to three inputs including modifiers and the button. For a
gesture, the movement is implicit. Record the press and drag when using the gesture.
On a graph, two-finger scrolling and pinch appear as alternatives for Pan and Zoom.
Removing an alternative leaves the other ways to pan or zoom in place.

You can also record a mouse button for a command. It runs over the canvas for that
command. A plain left click cancels command recording and still activates the
control you clicked. To use the left button for a command, hold a modifier or
another key while clicking. Mouse gestures can still use the left button alone.
Reset Section affects only the current category. **Reference** lists wheel controls.

## Default coverage

This checklist follows [Adobe’s published desktop shortcuts](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/workspace/shortcuts).
Only documented application keys ship as defaults. Other actions can be assigned in Preferences.
Use **Mod** for Ctrl on Windows and Linux, Command on Mac. **Alt** means Option on Mac.
Click the relevant view or tree to give it the keyboard. While editing text, normal text
editing takes priority. A Mac keyboard may require Fn for the function row and Fn+Delete
for forward Delete.

| Where | Keys | Result |
| --- | --- | --- |
| Window | Mod+N, Mod+O, Mod+S | Create a graph, open a package, save |
| Desktop | Mod+Shift+S | Save all packages |
| Window | Mod+Z, Mod+Y | Undo and redo |
| Window | Shift+Space | Expand the panel under the pointer. Repeat to restore the saved layout |
| Rendering | Shift+Escape, Escape, F5 | Suspend or resume, cancel an active cook, clear the evaluation cache |
| Graph | Z, F, F2 | Reset zoom, frame the selection or graph, visit the next pin |
| Graph | Mod+F, Escape | Search in a material graph: as you type, the nodes that do not match by name, variable or UID fade; Escape clears the search. The view and the selection stay |
| Function and FX-Map | Mod+F, Enter, Escape | Find existing nodes by name or type, advance with wraparound, close the search |
| Graph | Space | Add a node. Tab is optional in Graph preferences |
| Graph | Mod+A, Mod+C, Mod+V | Select all, copy, paste |
| Graph | Mod+D, Mod+Shift+D | Duplicate with or without links |
| Graph | Delete, Backspace | Remove, or remove and reconnect compatible links |
| Graph | H, V, S | Put selected nodes in a row or column, or snap them to the configured grid |
| Graph | Mod+E | Edit the embedded graph or open the linked source. Following links can be disabled in Graph preferences |
| Graph breadcrumb | Shift+F10 | Open the focused segment’s menu. Choose **Open in new tab** to keep the current view and open another at that segment |
| Desktop | Mod+PageDown, Mod+PageUp | Switch to the next or previous graph tab |
| Desktop on Windows and Linux | Ctrl+W | Close the current graph tab and select a neighboring tab. The last tab stays open |
| Material graph | X, Shift+D, Mod+B | Swap two selected wires, toggle selected nodes, open output export |
| Graph | Ctrl+F (Command+F on Mac) | Focus the graph search field. Enter moves to the next match in a Function, processor or FX-Map editor. |
| 2D | Z, F, Space | Actual size, fit, toggle tiling |
| 3D | R, Shift+R, F | Restore position, reset the current camera or light, frame |
| 3D | Alt+S, Alt+C | Save or copy a rendered image |
| Explorer | Ctrl+F4 on Windows and Linux or Command+W on Mac | Close the selected graph's tab. On a package row or the graph in the last tab, close the package and prompt for unsaved changes. |
| Explorer | Mod+R | Reload a saved package |
| Explorer | F2, Delete, Enter | Rename or remove a graph or folder, open a graph |

The [reference editing guide](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/workspace/graph-view/node-finder)
resolves a conflicting Mac entry in the overview. Command+C stays assigned to Copy.

## Mouse and trackpad checks

- On a Mac trackpad, scroll with two fingers to pan the graph and pinch to zoom.
  Scrolling continues to pan during momentum. The same gestures apply in the material,
  function, Pixel Processor, Value Processor, parameter and FX-Map graphs.
- In the graph and 2D view, wheel to zoom or drag vertically with Alt and the right
  button. Pan with the middle button or Mod and the right
  button. A plain right click opens the context menu where available.
- In the graph, Mod+click toggles a node. Drag a selection box with Mod to add
  or Shift to subtract. Hold Mod to bypass grid snapping when dragging nodes,
  comments, or navigation pins, or when resizing a frame.
- Select or move a frame using its title or the narrow strip inside its top edge.
  Hold Alt while moving it to leave its contents in place. Drag any edge or
  corner to resize. Escape cancels a resize. The open space inside a frame
  supports panning and box selection just like the rest of the canvas.
- In a material graph, selecting a node updates Properties and keeps the current
  2D image. Double-click a node to preview its first output or click a specific
  output pin. The view badges identify the nodes shown in Properties, the 2D
  view and the 3D view. Different 3D maps can have different source nodes.
- Click a graph breadcrumb to navigate within its tab. Right-click it and choose
  **Open in new tab** to create a separate view with its own breadcrumb history,
  selection and camera. The views appear side by side in the Graph panel’s title row.
  Both tabs edit the same graph.
- On material and function canvases, drag a connected input to move its wire, including with Shift.
  Hold Mod to branch from the same source. Alt+click a port to disconnect its links,
  then try Alt+click on a material graph wire to insert a dot or on a node to preview it.
- In 3D, drag left to orbit, wheel or drag right with Alt to zoom, and drag middle or
  Mod+right to pan. Shift+click selects a mesh. Hold Shift and drag left to orbit the
  first point light, then right to change its distance. Physical Control+Shift+right rotates the
  environment, including on Mac.

## Features without a matching action

There is one evaluation engine and one wire mode. F9, D (dock a node), and the
1/2/3 wire-mode selectors have no switch to operate. The graph supports ordinary
single wires. The editor does not implement dragging a node with the right button
into a viewer or a separate Alt marquee through frame borders. Find searches the
current canvas. Linked graphs open their source. Package reload does not reload a
single resource, and the tree’s rename, remove and open actions do not cover raw
resource files. There is no SBSAR publisher, so Mod+P stays free. Portable material export is a separate action.
