C. Application and website understanding
This is where things become interesting.

There are two possible ways an agent can interact with applications:

1. Semantic interaction

It uses information exposed by the application or operating system:
- Accessibility trees.
- UI Automation elements.
- DOM elements.
- Accessible names.
- Button and text-field properties.
For example:
Button:
  Name: Search
  Role: Button
  Enabled: True


2. Visual interaction

It interprets what appears on the screen:
Visual element:
  Object: Search icon
  Location: Top-right
  Confidence: 0.96


Skydive publicly emphasizes live visual observation and desktop interaction. Its exact balance of visual recognition and semantic application interfaces is not published.

A good NEXUSBlob implementation should support both.
4. How it understands commands like "play anything"
This requires more than mouse automation.

It needs an intelligent task planner.

Consider these requests:
User instruction	What AI must understand
Open Spotify	Application identification
Play Starboy	Music search and playback
Play something relaxing	Music preference and selection
Open Chrome	Application launching
Find my birthday calendar event	Calendar navigation and search
Copy all PDFs into one folder	File discovery and operations
Open YouTube and search Minecraft	Browser navigation and interaction
The key is converting natural language into a task plan.

Example:
User: "Play something relaxing on YouTube."

AI interpretation
{
  "intent": "play_media",
  "application": "YouTube",
  "query": "relaxing music",
  "action": "play",
  "selection_policy": "choose suitable result"
}


Execution plan
1. Check whether browser is open.
2. Open YouTube.
3. Find the search field.
4. Search relaxing music.
5. Evaluate results.
6. Choose a suitable result.
7. Start playback.
8. Verify playback. 5. How voice control works
This is another important part of Skydive.

Imagine saying:

"Open Chrome. Actually, don't use Chrome, open Edge instead. Search for my college website."

A conventional voice assistant might process the entire sentence first and only then start working.

Skydive is designed to start working while you're still describing the task.

Its documented audio architecture uses streaming audio tokens rather than requiring the user to record a complete audio clip and submit it afterward. 
OpenAI


The reconstructed voice pipeline looks like this:
Microphone

Your live voice

Audio streaming

Continuous incoming audio

AI understanding

Intent, context and task interpretation

Task execution

Computer actions while conversation continues

Audio/text response

Feedback and clarification


A particularly useful feature is interruption.

You can say:
- Stop.
- Wait.
- Don't click that.
- Use another application.
- Go back.
- Actually, do something else.
The agent must prioritize the human's input over its own ongoing actions.The visual overlay system It can use overlays to:
- Explain what it is doing.
- Highlight buttons.
- Draw simple visual annotations.
- Circle important elements.
- Teach you where to click.
- Communicate without constantly speaking.
This is not the same thing as controlling the computer.

There are two separate systems:
System	Responsibility
Computer control	Performs actual actions
Overlay renderer	Shows explanations and annotations
For NEXUSBlob, this could be implemented using an Electron transparent overlay window.

For example:
Electron Application
│
├── Main Window
│   └── NEXUS Chat
│
├── MINI BLOB
│   └── Voice / Status
│
└── Desktop Overlay
    ├── Cursor indicators
    ├── Click highlights
    ├── Bounding boxes
    ├── Instructions
    └── Drawing annotations


The overlay should never intercept mouse clicks unless explicitly requested. for now securyty ok 7. How Skydive prevents dangerous actions
A computer-control AI is potentially dangerous if it can freely operate a computer.

Imagine asking:

"Clean up my computer."

It might misunderstand and delete important files.

OpenAI describes a real-time safety stack that checks proposed actions. It can block actions, interrupt execution and request review before certain consequential operations. Users can also immediately stop the agent. 
OpenAI


For NEXUSBlob, I would implement these permission levels:
Action	Permission
Open applications	Allowed
Search websites	Allowed
Play/pause music	Allowed
Navigate folders	Allowed
Copy files	Allowed
Move files	Confirmation
Delete files	Confirmation
Send emails/messages	Confirmation
Install software	Confirmation
Run administrator commands	Explicit approval
Additional security:
1. An emergency stop button.
2. Human input always takes priority.
3. An action history.
4. File-operation previews.
5. Restricted application permissions.
6. No hidden background computer control.
7. No storing passwords in model prompts.
8. Protection against malicious instructions displayed inside websites and documents.
One important distinction: seeing a button labelled "Delete" does not mean the user authorized the AI to click it. this is from skydive new i thing but it helps us 
