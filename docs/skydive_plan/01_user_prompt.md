Open Spotify, search for Starboy by The Weeknd, and play it.

A computer-use agent needs to perform several operations:
1. Understand the request
   
   Extract the application, song, and desired result.
2. Observe the computer
   
   See the current desktop and determine whether Spotify is already open.
3. Plan the actions
   
   Decide how to open Spotify, search and select the correct song.
4. Execute
   
   Interact with the operating system, mouse, keyboard and application.
5. Observe continuously
   
   Check whether the application changed and whether the correct song is playing.
6. Complete the task
   
   Report success or recover from an error. 2. The most important technology: Live screen streaming
This is probably the biggest architectural difference between Skydive and traditional computer-use agents.
Traditional computer-use architecture
A traditional agent often works like this:
1. Capture screenshot

2. Send screenshot to AI

3. AI decides what to click

4. Execute mouse/keyboard action

5. Capture another screenshot

Repeat

The problem is latency.

Every screenshot, upload, model inference, response and action introduces delay.
Skydive's architecture
OpenAI publicly describes a different approach:
- Continuous live video of the desktop instead of waiting for individual screenshots.
- Streaming audio tokens when the user speaks.
- An optimized inference stack for real-time visual and audio processing.
- A rebuilt connection between the AI and the computer for faster control.
Officially documented
Your computer

Live desktop video + application state

Continuous streaming

Real-time AI inference

Visual understanding + language + audio

Streaming control and feedback

Computer-control interface

Mouse, keyboard, navigation and overlays

Visible result on your desktopThe AI can see the desktop while the application is opening. It doesn't necessarily need to wait for an entire action sequence to finish before receiving new visual information.

It can react to changes as they happen. for cntroling vomputer A. Mouse control
[Anthropic ACI (AI Agent Computer Interface)](https://images.openai.com/static-rsc-4/MjbmzqKDW_MGeh8rtLmihcRglDrPIrtsHYRsgXWlWZR1xDa_Nu9Y1szDxmQkXTUFhQiZ6LxejohWyW0B_h8d3poj8fq-ayjZIzCpsY9SAeTF52r50ErrV-aj--cp1NxcpXFHfGk8k_GffBySQx8FCB3M6PQI8d9hF2Dp55vdWY?purpose=inline)[cobusgreyling.substack.com](https://cobusgreyling.substack.com/p/anthropic-aci-ai-agent-computer-interface?utm_source=chatgpt.com)
The computer-control layer needs operations such as:
Operation
Purpose
Move
Move cursor to coordinates
Click
Select a button or icon
Double-click
Open an application or file
Right-click
Open context menu
Scroll
Navigate pages
Drag
Move files or resize elements
Hold
Keep a mouse button pressed
A model might identify a target visually:
Target: Spotify search button Screen position: x=850, y=120 Action: Click
The computer-control software then converts that into an actual mouse event.
Important: We know Skydive supports mouse control. OpenAI has not publicly disclosed the exact low-level mouse injection library or internal action protocol.
B. Keyboard control
It needs to support:
Normal text input.
Enter, Escape, Tab and Backspace.
Ctrl+C and Ctrl+V.
Alt+Tab.
Ctrl+A.
Keyboard combinations.
Holding keys.
Typing into different applications.
Example:
Action 1: Press Win Action 2: Type Spotify Action 3: Press Enter Action 4: Wait for application Action 5: Ctrl+L or application search shortcut Action 6: Type Starboy Action 7: Select correct result Action 8: Press Play                 first do this  like its possibal if its we are making this plan ok so make file in that 2 files one for my promt and second for your replay to my promt no editting ok so yaa that i have given you is it possbal to do with 3 b perameter ai modal 
