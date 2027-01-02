# LearnQuiz Gemini · Learning app demo

## Before recording

Follow the [local setup](../README.md#run-locally) through the asset build. Stop any server on port 8000. With a local `DATABASE_URL` whose role can create schemas, run `cargo run --locked -- --demo`. Open [localhost:8000](http://localhost:8000) as a fresh guest.

Demo mode is off by default. Only `--demo` is needed for this take. Leave `GEMINI_API_KEY`, `GEMINI_TTS_ENABLED` and `GEMINI_FILE_SEARCH` unset. Read aloud and File Search are off by default. Keep the **Local demo · Sample content and grading** banner visible. The lesson, questions, grading and citations are samples.

## Shot list and narration · 80 seconds

Read only the quoted lines. Hold each shot until the next cue.

### 0:00–0:10 · Start as a guest

Frame **The water cycle** on the home page. Choose **Start as a guest**.

> Where does the water in a puddle go when it dries up? I’ll try a sample lesson in LearnQuiz Gemini to find out.

### 0:10–0:20 · Pick a lesson

Show all three lessons. Choose **Start quiz** under **From ocean to air**.

> I can follow water from the ocean into a cloud and back to Earth. I’m curious about that first step.

### 0:20–0:31 · Try an answer

Hold on the lake question. Type `rain` and choose **Check answer**.

> What process turns liquid water at the surface of a lake into vapor? I know rain is part of the cycle. Let’s try that.

### 0:31–0:44 · Show the correction

Keep **Incorrect**, the puddle explanation and **Sample answer · evaporation** together in frame.

> I got the direction backwards. Rain brings water down. Picture that puddle shrinking on a warm day. The water goes into the air as vapor. That’s evaporation.

### 0:44–0:56 · Show the citation

Point to **Sample source · USGS Water Cycle** below the correction. Stay on this screen without refreshing. The source appears only on first delivery.

> This sample citation links to the U.S. Geological Survey. In live quizzes, Gemini checks each proposed answer against Google Search results before I see the question.

### 0:56–1:08 · Apply the idea

Choose **Next question**. Type `sun`, choose **Check answer** and pause on **Correct**.

> So what star supplies the energy that drives ocean evaporation? I’m thinking of that warm puddle again. The Sun! Its energy helps water molecules escape the surface.

### 1:08–1:20 · Return to the first question

Choose **Finish & see review**. End on **Next review** with the local date, time and lake question visible.

> There’s the lake question again, scheduled for review twenty-four hours after my answer. When I come back, I’ll picture that puddle and try to remember the word.

## Another take

On the home page, choose **Reset demo** and confirm to delete this demo guest’s paths and reviews. Start again as a guest.
