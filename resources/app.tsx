import { createInertiaApp } from '@inertiajs/react'
import { useEffect, useRef, useState, type SubmitEvent } from 'react'
import { createRoot } from 'react-dom/client'
import './app.css'
import book from './book.svg'
import water from './water.svg'

type SavedPath = { id: string, topic: string }
type HomeProps = {
  email: string | null
  geminiAvailable: boolean
  fileSearchAvailable: boolean
  fileIndexed: boolean
  demo: boolean
  reviewAt: number | null
  nextReview: { id: string, prompt: string } | null
  paths: SavedPath[]
  path: SavedPath & { fromDocument: boolean, lessons: { title: string, objective: string }[] } | null
}

async function apiRequest(path: string, data?: Record<string, string | number> | File, signal?: AbortSignal) {
  const response = await fetch(path, {
    signal,
    method: data ? 'POST' : 'GET',
    mode: 'same-origin',
    headers: { 'Content-Type': data instanceof File ? 'application/octet-stream' : 'application/json', 'X-LearnQuiz': '1' },
    body: data instanceof File ? data : JSON.stringify(data),
  }).catch(() => {
    throw new Error('Can’t reach LearnQuiz. Check your connection and try again.')
  })
  if (!response.ok) {
    const body = await response.json().catch(() => null)
    throw new Error(body?.error || 'Request failed. Please try again.')
  }
  return response
}

function Account({ email }: Pick<HomeProps, 'email'>) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [register, setRegister] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const action = register ? 'Create account' : 'Log in'

  async function authenticate(path: string, data: Record<string, string>) {
    setBusy(true)
    setError('')
    try {
      await apiRequest(path, data)
      if (path === '/register') window.location.reload()
      else window.location.assign('/')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
      setBusy(false)
    }
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault()
    const fields = new FormData(event.currentTarget)
    const password = String(fields.get('password'))
    const length = new TextEncoder().encode(password).length
    if (length < 10 || length > 72) {
      setError('Use a password of 10–72 bytes. Some characters use more than one byte.')
      return
    }
    authenticate(register ? '/register' : '/login', { email: String(fields.get('email')).trim(), password })
  }

  if (email) {
    return <div className="flex min-w-0 items-center gap-3">
      <span className="truncate text-sm">{email}</span>
      <button className="secondary shrink-0" disabled={busy} onClick={() => authenticate('/logout', {})}>Log out</button>
      {error && <p role="alert">{error}</p>}
    </div>
  }

  function open(create: boolean) {
    setRegister(create)
    setError('')
    dialog.current?.showModal()
  }

  return <>
    <div className="flex items-center gap-3 sm:gap-6">
      <button onClick={() => open(false)}>Log in</button>
      <button className="secondary" onClick={() => open(true)}>Create account</button>
    </div>
    <dialog ref={dialog} aria-labelledby="account-title" onCancel={event => {
      if (busy) event.preventDefault()
    }} onClose={event => event.currentTarget.querySelector('form')?.reset()}>
      <form className="grid gap-5" onSubmit={submit}>
        <div className="flex items-center justify-between">
          <h2 id="account-title">{action}</h2>
          <button type="button" aria-label="Close" disabled={busy} className="size-10 text-2xl"
            onClick={() => dialog.current?.close()}>×</button>
        </div>
        {register && <p>Your paths and reviews will stay with this account.</p>}
        <label>Email
          <input type="email" name="email" required autoComplete="username" autoFocus />
        </label>
        <label>Password {register && <span className="text-sm">(10–72 bytes)</span>}
          <input type="password" name="password" required autoComplete={register ? 'new-password' : 'current-password'} />
        </label>
        {error && <p role="alert">{error}</p>}
        <button className="primary" disabled={busy}>{busy ? 'Please wait…' : action}</button>
      </form>
    </dialog>
  </>
}

function NewPath({ geminiAvailable, fileSearchAvailable, demo, email, paths }: HomeProps) {
  const [topic, setTopic] = useState(demo ? 'The water cycle' : '')
  const [file, setFile] = useState<File | null>(null)
  const [consent, setConsent] = useState(false)
  const picker = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault()
    if (file && (!file.size || file.size > 5 * 1024 * 1024)) {
      setError('Choose a non-empty PDF, JPEG or PNG up to 5 MiB.')
      return
    }
    if (!file && [...topic.trim()].length > 200) {
      setError('Use 200 characters or fewer for your topic.')
      return
    }
    setBusy(true)
    setError('')
    try {
      const index = file && fileSearchAvailable && consent
      const response = file
        ? await apiRequest(index ? '/paths/document?index=true' : '/paths/document', file)
        : await apiRequest('/paths', { topic: topic.trim() })
      const { id, indexed } = await response.json()
      window.location.assign(`/paths/${id}${index && !indexed ? '#index-failed' : ''}`)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
      setBusy(false)
    }
  }

  if (demo) {
    return <form className="welcome" onSubmit={submit}>
      <img className="mx-auto mb-7 w-64 sm:w-80" src={water} alt="" />
      <p className="eyebrow">Science · 3 lessons</p>
      <h1 className="mt-3">The water <em>cycle</em></h1>
      <button className="primary mt-8" disabled={busy}>
        {busy ? 'Opening…' : error ? 'Try again' : email ? 'Start demo' : 'Start as a guest'} <span aria-hidden="true">→</span>
      </button>
      {error && <p className="mt-4" role="alert">{error}</p>}
    </form>
  }

  return <section className={paths.length ? 'new-path' : 'welcome'}>
    {paths.length ? <h2>New path</h2> : <>
      <img className="mx-auto mb-7 w-48 sm:w-60" src={book} alt="" />
      <h1>What will you <em>learn?</em></h1>
    </>}
    <form className="mx-auto mt-6" onSubmit={submit}>
      {file && <p id="file-privacy" className="mb-3 text-sm" role="status">
        When you create a path, LearnQuiz sends the file to Google Gemini and discards the original.
      </p>}
      {file && fileSearchAvailable && <label className="mb-4 flex items-start gap-3 text-left text-sm">
        <input type="checkbox" className="mt-0.5 size-5! shrink-0 p-0! accent-(--violet)" disabled={busy}
          checked={consent} onChange={event => setConsent(event.target.checked)} />
        Let Google store a machine transcript for cited answers. LearnQuiz requests deletion after 7 days or when I remove it.
      </label>}
      <div className="topic flex flex-col gap-2 sm:flex-row">
        {file ? <div className="flex min-w-0 flex-1 items-center gap-3 px-3 py-2">
          <span className="truncate" dir="auto">{file.name}</span>
          <button type="button" disabled={busy} onClick={() => {
            if (picker.current) picker.current.value = ''
            setFile(null)
            setConsent(false)
            setError('')
          }}>Remove</button>
        </div> : <input aria-label="Topic" required placeholder="Enter a topic" value={topic}
          disabled={!geminiAvailable || busy}
          onChange={event => {
            setTopic(event.target.value)
            setError('')
          }} />}
        <button className="primary shrink-0" aria-describedby={file ? 'file-privacy' : undefined}
          disabled={!geminiAvailable || busy || (!file && !topic.trim())}>
          {busy ? 'Creating…' : error ? 'Try again' : email || paths.length ? 'Create path' : 'Start as a guest'}
        </button>
      </div>
      {geminiAvailable && <div className="mt-4">
        <label className="relative inline-block cursor-pointer rounded-lg font-semibold text-(--violet) focus-within:outline-2 focus-within:outline-offset-4">
          {file ? 'Choose another file' : 'Or choose a PDF or photo'}
          <input type="file" ref={picker} className="sr-only" accept="application/pdf,image/jpeg,image/png"
            aria-describedby="upload-details" disabled={busy} onChange={event => {
              setFile(event.target.files?.[0] ?? null)
              setConsent(false)
              setError('')
            }} />
        </label>
        <p id="upload-details" className="mt-2 text-sm">
          One PDF (up to 10 pages), JPEG or PNG up to 5 MiB.
        </p>
      </div>}
    </form>
    {!geminiAvailable && <p className="mt-4">Creating new paths is currently unavailable.</p>}
    {error && <p className="mt-4" role="alert">{error}</p>}
  </section>
}

type Question = { id: string, prompt: string }
const verdicts = { correct: 'Correct', partial: 'Partly correct', incorrect: 'Incorrect' }
type Result = {
  answer: string
  grade: keyof typeof verdicts
  feedback: string
  speechUrl?: string
  sources?: { title: string, uri: string }[]
  suggestions?: string
  next: Question | null
}

function ReadAloud({ url }: { url: string }) {
  const [audio] = useState(() => typeof Audio === 'function' && typeof AbortController === 'function'
    && typeof URL.createObjectURL === 'function' ? new Audio() : null)
  const request = useRef<AbortController | null>(null)
  const [state, setState] = useState<'idle' | 'loading' | 'ready' | 'playing' | 'error'>('idle')

  useEffect(() => {
    if (!audio) return
    const release = () => {
      request.current?.abort()
      audio.pause()
      if (audio.src) URL.revokeObjectURL(audio.src)
      audio.removeAttribute('src')
      audio.load()
      setState('idle')
    }
    audio.onended = () => setState('idle')
    audio.onerror = () => {
      release()
      setState('error')
    }
    window.addEventListener('pagehide', release)
    return () => {
      window.removeEventListener('pagehide', release)
      audio.onended = audio.onerror = null
      release()
    }
  }, [audio])

  if (!audio?.canPlayType('audio/wav')) return null

  async function toggle() {
    if (!audio) return
    if (state === 'loading' || state === 'playing') {
      request.current?.abort()
      audio.pause()
      if (audio.src) audio.currentTime = 0
      setState('idle')
      return
    }
    const controller = new AbortController()
    request.current = controller
    setState('loading')
    try {
      if (!audio.src) {
        const response = await apiRequest(url, {}, controller.signal)
        const clip = await response.blob()
        if (controller.signal.aborted) return
        audio.src = URL.createObjectURL(clip)
      }
      await audio.play()
      if (!controller.signal.aborted) setState('playing')
    } catch (error) {
      if (controller.signal.aborted) return
      setState(audio.src && error instanceof DOMException && error.name === 'NotAllowedError' ? 'ready' : 'error')
    }
  }

  return <>
    <button type="button" className="secondary justify-self-start" onClick={toggle}>
      {state === 'loading' ? 'Stop loading audio' : state === 'playing' ? 'Stop reading' :
        state === 'ready' ? 'Play audio' : 'Read aloud'}
    </button>
    {state === 'error' && <p role="alert">Couldn’t play the explanation.</p>}
  </>
}

function safeStyle(css: string) {
  return !/\\|@(?!media\b)|:host/i.test(css)
    && [...css.matchAll(/\b([\w-]+)\(/g)].every(([, name]) =>
      /^(media|rgb|rgba|hsl|hsla|calc|var|min|max|clamp|translate[XY]?|scale|rotate|linear-gradient)$/i.test(name))
}

function searchSuggestions(html: string) {
  const template = document.createElement('template')
  template.innerHTML = html
  const markup = template.content
  for (const element of markup.querySelectorAll('*')) {
    if (!/^(style|div|span|a|svg|g|path|circle|rect|defs|clipPath|title|linearGradient|stop)$/.test(element.localName)) return
    if (element.localName === 'style' && (element.children.length || !safeStyle(element.textContent))) return
    for (const { name, value } of element.attributes) {
      if (name === 'href' && element.localName === 'a') {
        if (!/^https:\/\/([a-z0-9-]+\.)*google\.com\//i.test(value)) return
      } else if (name === 'target') {
        if (!/^_(blank|self)$/i.test(value)) return
      } else if (name === 'rel') {
        if (/(^|\s)opener(\s|$)/i.test(value)) return
      } else if (name === 'style' || name === 'fill' || name === 'stroke') {
        if (!safeStyle(value)) return
      } else if (name === 'clip-path') {
        if (!/^url\(#[\w-]+\)$/.test(value)) return
      } else if (!/^(id|class|dir|lang|aria-label|aria-hidden|role|tabindex|title|xmlns|xmlns:xlink|viewBox|enable-background|focusable|preserveAspectRatio|width|height|d|fill-rule|clip-rule|stroke-width|stroke-linecap|stroke-linejoin|opacity|x|y|cx|cy|r|rx|ry|transform|offset|stop-color)$/.test(name)) return
    }
  }
  if (markup.querySelector('a[href]')) return markup
}

function savedQuiz(key: string) {
  try {
    return sessionStorage.getItem(key)
  } catch {
    return null
  }
}

function saveQuiz(key: string, value: string | null) {
  try {
    if (value) sessionStorage.setItem(key, value)
    else sessionStorage.removeItem(key)
  } catch {
    return
  }
}

function Lessons({ path, geminiAvailable, demo, fileSearchAvailable, fileIndexed }: HomeProps & { path: NonNullable<HomeProps['path']> }) {
  const key = `quiz:${path.id}`
  const [active, setActive] = useState<number | null>(null)
  const [question, setQuestion] = useState<Question | null>(null)
  const [answer, setAnswer] = useState('')
  const [result, setResult] = useState<(Result & { markup?: DocumentFragment }) | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [resuming, setResuming] = useState(() => savedQuiz(key))
  const startButtons = useRef<(HTMLButtonElement | null)[]>([])

  async function resume(id: string) {
    setBusy(true)
    setError('')
    try {
      const response = await apiRequest(`/questions/${encodeURIComponent(id)}`)
      const data = await response.json()
      if (data.pathId !== path.id) throw new Error('This quiz belongs to a different path.')
      setActive(data.lesson - 1)
      setQuestion({ id, prompt: data.prompt })
      setAnswer(data.submission ?? savedQuiz(key + ':draft') ?? '')
      setResult(data.result)
      setResuming(null)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
    } finally {
      setBusy(false)
    }
  }

  useEffect(() => {
    if (resuming) resume(resuming)
  }, [resuming])

  function advance(next: Question | null) {
    saveQuiz(key, next?.id ?? null)
    saveQuiz(key + ':draft', null)
    setResuming(null)
    setQuestion(next)
    if (!next) {
      const index = active ?? 0
      setActive(null)
      requestAnimationFrame(() => startButtons.current[index]?.focus())
    }
    setAnswer('')
    setResult(null)
    setError('')
  }

  async function submit(index: number) {
    setActive(index)
    setBusy(true)
    setError('')
    try {
      if (!question) {
        const response = await apiRequest(`/quizzes/${path.id}/${index + 1}`, {})
        advance(await response.json())
      } else {
        const response = await apiRequest(`/questions/${question.id}/answer`, { answer: answer.trim() })
        const data: Result = await response.json()
        if (data.suggestions === undefined && data.sources === undefined) {
          setResult(data)
        } else {
          const markup = searchSuggestions(data.suggestions ?? '')
          if (!markup || !data.sources?.length || data.sources.some(source => !/^https:\/\//i.test(source.uri))) {
            throw new Error('Couldn’t display the verified answer with its sources. Please restart the quiz.')
          }
          setResult({ ...data, markup })
        }
        saveQuiz(key + ':draft', null)
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
    } finally {
      setBusy(false)
    }
  }

  if (resuming) return <div className="grid justify-items-start gap-4">
    {error ? <>
      <p role="alert">{error}</p>
      <button className="primary" onClick={() => resume(resuming)}>Try again</button>
      <button onClick={() => advance(null)}>Exit quiz</button>
    </> : <p role="status">Resuming quiz…</p>}
  </div>

  if (question && active !== null) return <>
    <button className="back" disabled={busy} onClick={() => advance(null)}>← Exit quiz</button>
    <p className="eyebrow mt-6">Lesson {active + 1} · {path.lessons[active].title}</p>
    <h1 className="question" id="prompt">{question.prompt}</h1>
    {result ? <section className="mt-5 grid gap-4">
      <p>Your answer was <q>{answer.trim()}</q></p>
      <div className={`feedback ${result.grade}`}>
        <h2 className="font-bold" tabIndex={-1} ref={node => node?.focus()}>{verdicts[result.grade]}</h2>
        <p className="mt-1">{result.feedback}</p>
        <p className="mt-3 whitespace-pre-line"><strong>{demo ? 'Sample answer' : 'Verified answer'}</strong> · {result.answer}</p>
      </div>
      {result.speechUrl && <ReadAloud key={question.id} url={result.speechUrl} />}
      {result.sources && <ul aria-label="Sources" className="space-y-1">
        {result.sources.map(({ title, uri }) => <li key={uri}>
          <a className="text-(--violet) underline" href={uri} target="_blank" rel="noopener noreferrer">{title}</a>
        </li>)}
      </ul>}
      <meta name="referrer" content="no-referrer" />
      {result.markup && <div className="min-w-0 [contain:content]" ref={node => {
        if (!node || !result.markup) return
        const root = node.shadowRoot ?? node.attachShadow({ mode: 'open' })
        root.replaceChildren(result.markup.cloneNode(true))
      }} />}
      <button className="primary justify-self-start" onClick={() => {
        advance(result.next)
        if (!result.next) window.location.assign('/#review')
      }}>{result.next ? 'Next question' : 'Finish & see review'} <span aria-hidden="true">→</span></button>
    </section> : <form className="mt-7 grid gap-4" onSubmit={event => {
      event.preventDefault()
      if (!busy && answer.trim()) submit(active)
    }}>
      <input key={question.id} className="border border-[#ccc6d8] bg-white" aria-labelledby="prompt" autoFocus
        placeholder={demo ? 'One-word answer' : 'Your answer'} value={answer} maxLength={500} required readOnly={busy}
        onChange={event => {
          setAnswer(event.target.value)
          saveQuiz(key + ':draft', event.target.value)
          setError('')
        }} />
      <button className="primary justify-self-start" disabled={busy || !answer.trim()}>
        {busy ? 'Checking…' : error ? 'Try again' : 'Check answer'}
      </button>
      {error && <p role="alert">{error}</p>}
    </form>}
  </>

  return <>
    <a className="back" href="/">← Home</a>
    <p className="eyebrow mt-6">Learning path · {path.lessons.length} lessons</p>
    <h1 className="mt-2">{path.topic}</h1>
    {fileIndexed && <FileSearch key={`file-${path.id}`} path={path} available={fileSearchAvailable} />}
    {path.fromDocument && !fileIndexed && window.location.hash === '#index-failed' &&
      <p className="mt-6" role="status">We couldn’t index the transcript for questions. Your lessons are saved and ready to use.</p>}
    <ol className="lessons mt-7">
      {path.lessons.map((lesson, index) => <li key={index}>
        <span className="number" aria-hidden="true">{index + 1}</span>
        <div>
          <h2>{lesson.title}</h2>
          <p className="mt-1">{lesson.objective}</p>
          {active === index && error && <p className="mt-3" role="alert">{error}</p>}
        </div>
        {geminiAvailable && !path.fromDocument && <button className={index === 0 ? 'primary' : 'secondary'}
          ref={node => { startButtons.current[index] = node }}
          aria-label={`${active === index && error ? 'Try again' : 'Start quiz'}: ${lesson.title}`} disabled={busy} onClick={() => submit(index)}>
          {active === index && busy ? 'Preparing…' : active === index && error ? 'Try again' : 'Start quiz'}
        </button>}
      </li>)}
    </ol>
  </>
}

function FileSearch({ path, available }: { path: NonNullable<HomeProps['path']>, available: boolean }) {
  const [position, setPosition] = useState(1)
  const [question, setQuestion] = useState('')
  const [result, setResult] = useState<{ answer: string, passage: string } | null>(null)
  const [busy, setBusy] = useState<'ask' | 'remove' | null>(null)
  const [removed, setRemoved] = useState(false)
  const [error, setError] = useState('')

  async function request(action: 'ask' | 'remove') {
    setBusy(action)
    setError('')
    setResult(null)
    try {
      const response = await apiRequest(`/files/${path.id}/${action}`, action === 'ask' ? { question: question.trim(), position } : {})
      if (action === 'ask') setResult(await response.json())
      else setRemoved(true)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Please try again.')
    } finally {
      setBusy(null)
    }
  }

  if (removed) return <p role="status" className="mt-6">Transcript removed. Your lessons are still saved.</p>

  return <div className="mt-8 grid gap-4">
    {available && <form className="grid gap-4" onSubmit={event => {
      event.preventDefault()
      if (!busy && question.trim()) request('ask')
    }} onChange={() => {
      setResult(null)
      setError('')
    }}>
      <label className="grid min-w-0 gap-2">Lesson
        <select className="min-w-0 rounded-[.875rem] border border-[#ccc6d8] bg-white p-3.5"
          value={position} disabled={!!busy} onChange={event => setPosition(Number(event.target.value))}>
          {path.lessons.map(({ title }, index) => <option key={index} value={index + 1}>{index + 1}. {title}</option>)}
        </select>
      </label>
      <label className="grid gap-2">Ask about this lesson
        <input className="border border-[#ccc6d8] bg-white" required maxLength={500}
          value={question} disabled={!!busy} onChange={event => setQuestion(event.target.value)} />
      </label>
      <button className="primary justify-self-start" disabled={!!busy || !question.trim()}>
        {busy === 'ask' ? 'Searching transcript…' : 'Ask question'}
      </button>
    </form>}
    {result && <div role="status" className="whitespace-pre-line">
      <p>{result.answer}</p>
      <h3 className="mt-4 font-bold">From the machine transcript</h3>
      <blockquote className="mt-2 border-l-2 border-(--violet) pl-3">“{result.passage}”</blockquote>
    </div>}
    {error && <p role="alert">{error}</p>}
    <button className="secondary justify-self-start" disabled={!!busy} onClick={() => request('remove')}>
      {busy === 'remove' ? 'Removing…' : 'Remove indexed transcript'}
    </button>
  </div>
}

function ResetDemo() {
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  async function reset() {
    if (!window.confirm('Delete this demo guest’s paths and reviews and start over?')) return
    setBusy(true)
    setError('')
    try {
      await apiRequest('/demo/reset', {})
      window.location.replace('/')
    } catch (e) {
      setBusy(false)
      setError(e instanceof Error ? e.message : 'Please try again.')
    }
  }

  return <div className="mt-6">
    <button className="back" disabled={busy} onClick={reset}>Reset demo</button>
    {error && <p role="alert">{error}</p>}
  </div>
}

function Home(props: HomeProps) {
  const { email, demo, geminiAvailable, nextReview, reviewAt, paths, path } = props
  const date = reviewAt ? new Date(reviewAt * 1000) : null
  return <>
    <header className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-2 px-4 py-4 sm:px-10 sm:py-6">
      <a href="/" className="flex items-center gap-2 text-xl font-bold tracking-tight">
        <svg width="28" height="28" viewBox="0 0 30 30" aria-hidden="true" fill="var(--violet)">
          <path d="M1 4q8 0 13 5v18Q9 22 1 22zm28 0q-8 0-13 5v18q5-5 13-5z"/>
        </svg>
        <span>LearnQuiz<span className="max-sm:sr-only"> Gemini</span></span>
      </a>
      <Account email={email} />
    </header>
    {geminiAvailable && <p className="banner">{demo ? 'Local demo · Sample content and grading' : 'Live generation with Gemini'}</p>}
    <main className="mx-auto max-w-2xl px-5 pt-7 pb-14 wrap-anywhere sm:pt-12">
      {path ? <article>
        <Lessons key={path.id} {...props} path={path} />
      </article> : <>
        {nextReview && <section id="review" className="review" aria-labelledby="review-title">
          <h1 id="review-title">Next review</h1>
          <p className="eyebrow mt-4">{date ? <time dateTime={date.toISOString()}>
            {date.toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' })}
          </time> : 'Due now'}</p>
          <p className="mt-2 text-xl font-medium whitespace-pre-wrap">{nextReview.prompt}</p>
        </section>}
        {paths.length > 0 && <nav aria-labelledby="saved" className={nextReview ? 'mt-10' : ''}>
          {nextReview ? <h2 id="saved">Saved paths</h2> : <h1 id="saved">Saved paths</h1>}
          <ul className="mt-4 divide-y divide-[#ded9e8]">
            {paths.map(saved => <li key={saved.id}>
              <a href={`/paths/${saved.id}`} className="flex justify-between gap-4 py-4 text-lg font-semibold text-(--violet) hover:underline">
                {saved.topic} <span aria-hidden="true">→</span>
              </a>
            </li>)}
          </ul>
        </nav>}
        {demo && paths.length ? !email && <ResetDemo /> : <NewPath {...props} />}
      </>}
    </main>
  </>
}

createInertiaApp({
  resolve: () => Home,
  progress: false,
  setup({ el, App, props }) {
    createRoot(el).render(<App {...props} />)
  },
})
