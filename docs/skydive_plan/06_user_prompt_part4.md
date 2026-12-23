NEXUSBlob will combine Windows UI Automation + browser DOM/accessibility + screenshot-based vision.
How the perception system works
Technology	Responsibility
Windows UI Automation	Find desktop buttons, text fields, menus and windows
Browser DOM / Accessibility	Understand websites and interact with web controls this is plan too ok now open file you replay
OCR	Read visible text
Vision model	Understand visual layouts, icons and unfamiliar interfaces
Screenshot capture	Give the agent visual context when needed
Example: Organizing files
You say: "Organize my Downloads folder by file type."
1. NEXUSBlob opens File Explorer.
2. Reads the folder structure and file metadata.
3. Creates a proposed organization plan.
4. Shows which files and folders will be moved.
5. Requests your approval before modifying files.
6. Executes approved operations.
7. Verifies that the files are in the expected locations.
No unnecessary vision-model calls are needed if Windows APIs can provide the information.
Architecture decisions confirmed so far
Automatically save verified successful workflows

Ask for approval for sensitive operations every time

Automatically discover installed applications

Allow manual app and website registration

Support browser extensions where technically possible

Use small models for simple tasks and larger models for complex planning

Use saved workflows for repeated tasks

Use vision only when necessary

Use deterministic code for execution

Hybrid workflow replay: semantic → accessibility → vision → coordinates

Hybrid perception: UI Automation + DOM + screenshots


Next decision: How should NEXUSBlob control the mouse and keyboard?
I recommend three execution methods working together:
1. Native Windows APIs: Reliable keyboard, mouse and window operations.
2. UI Automation: Interact directly with real application controls.
3. Visual mouse control: Move, click, drag, scroll and type based on screen coordinates.
This allows NEXUSBlob to control applications even when they don't expose accessible controls.  NEXUSBlob interaction policy
Once you authorize a task, NEXUSBlob can perform multiple actions without interrupting you:
- Move the mouse.
- Click buttons and menus.
- Type text.
- Scroll pages.
- Drag and drop.
- Switch between applications.
- Navigate websites.
- Execute saved workflows.
- Verify results and recover from ordinary errors.
It does not need approval for every click.
But sensitive actions still require approval
Action	Approval
Open applications / websites	Not required
Search and browse	Not required
Play, pause or change music	Not required
Click, type, scroll and drag	Not required
Read and inspect files	Not required within granted access
Move or rename files	Required
Edit or overwrite files	Required
Delete files	Required
Send emails or messages	Required
Make purchases or payments	Required
Install software / administrator actions	Required
The key distinction is task authorization versus sensitive-action authorization. Approving an overall task does not automatically authorize a sensitive operation encountered during it.
One more important safety feature
I recommend adding an emergency stop:
- ESC — immediately stop ongoing computer control.
- A visible Stop button in the NEXUSBlob interface.
- Stop issuing new actions immediately and safely release held mouse/keyboard inputs.
This should work even when the AI model is busy.
Next decision: What happens when NEXUSBlob makes a mistake?
For example, it searches Spotify for the wrong song, clicks the wrong button, or cannot find a particular file.

My recommendation:

Automatic recovery system
1. Detect that the expected result did not happen.
2. Stop the current action sequence.
3. Reinspect the screen and application state.
4. Try another interaction method.
5. Retry a limited number of times.
6. If unsuccessful, explain the problem and ask you what to do.
It should never endlessly repeat clicks or continue blindly after losing track of the interface. Let's make this an architectural feature.
NEXUSBlob Recovery System
Recovery Center
Proposed feature

Undo last action

Reverse a supported recent operation.


Restore files

Recover files from Recycle Bin.


Action history

See what the AI changed.


Restore point

Recover backed-up versions where available.



Available in both interfaces
Main NEXUSBlob application

MINI BLOB floating interface


Example: AI accidentally deletes the wrong file
Suppose you have:
- Project_Final.docx
- Project_Final_Updated.docx
NEXUSBlob misunderstands and deletes the wrong file.

The recovery process:
1. Detect the unexpected deletion.
2. Check whether the file went to the Windows Recycle Bin.
3. Identify the exact file using its original path and file identity, not just its name.
4. Offer a Restore action in MINI BLOB and Recovery Center.
5. Restore it to its original location if possible.
6. Verify that recovery succeeded.
Example MINI BLOB recovery notification
File deletion detected

NEXUSBlob deleted Project_Final_Updated.docx.

Original location: Downloads/Projects/
Restore fileView history
Illustrative interface, not a live file operation.
Important technical details
We should not rely exclusively on Ctrl+Z.
Recovery method	What it can recover
Ctrl+Z	Some recent application operations
Windows Recycle Bin	Normally deleted files
Operation journal	Tracked moves, renames and changes
Temporary backups	Previous versions of supported edited files
Cloud/version history	Versions provided by supported services
Important: Permanent deletion, overwriting without a backup, and some external application operations may not be recoverable. NEXUSBlob must never promise recovery when it cannot guarantee it.
My recommendation: Add a Recovery Journal
Before performing an approved file modification, NEXUSBlob should record:
- Original file path and identity.
- Intended operation.
- Original metadata.
- Backup or recovery method, where supported.
- Execution result.
- Recovery status.
This also gives us an important design principle:

NEXUSBlob should be designed not only to perform actions, but also to reverse mistakes whenever technically possible.
