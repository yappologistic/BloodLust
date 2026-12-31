// The way to BloodLust: a small server of its own on this computer.

/** Long enough for a busy computer, and short enough for a person who waits. */
const PATIENCE = 4000;
/** The server of a stream is asked, too. BloodLust itself waits no longer than this. */
const LONG_PATIENCE = 10000;

/**
 * `away`: nobody is there. `late`: it does not answer in time. `unsure`: the same, and it may have
 * heard. `key`: it does not know us. `busy`: too much at once. `odd`: the rest.
 */
export class DoorError extends Error {
	constructor(why, detail) {
		super(detail);
		this.why = why;
	}
}

export class Door {
	constructor({ port, key }, fetch = globalThis.fetch.bind(globalThis)) {
		this.base = `http://127.0.0.1:${port}`;
		this.key = key;
		this.fetch = fetch;
	}

	/** Links for BloodLust, and any text that has links in it. */
	offer(links, text = "") {
		const offer = { via: "browser", text, links, quiet: false, folder: null, queue: null, start: "now" };
		return this.#ask("POST", "/offer", { offer, queue: null }).catch((error) => {
			throw error.why === "late" ? new DoorError("unsure", error.message) : error;
		});
	}

	/** Those that a stream has, as `{ label, url }`, the best first. */
	qualities(link) {
		return this.#ask("POST", "/qualities", link, LONG_PATIENCE);
	}

	downloads() {
		return this.#ask("GET", "/downloads");
	}

	/** All of them when there are none. */
	pause(ids = []) {
		return this.#ask("POST", "/pause", { ids });
	}

	/** All of them when there are none. */
	resume(ids = []) {
		return this.#ask("POST", "/resume", { ids });
	}

	/** Brings the window to the front. */
	show() {
		return this.#ask("POST", "/show");
	}

	async #ask(method, path, body, patience = PATIENCE) {
		const headers = { Authorization: `Bearer ${this.key}` };
		if (body) headers["Content-Type"] = "application/json";
		let answer;
		let read;
		try {
			answer = await this.fetch(this.base + path, {
				method,
				headers,
				body: body && JSON.stringify(body),
				signal: AbortSignal.timeout(patience),
				cache: "no-store",
				credentials: "omit",
			});
			read = answer.status === 200 ? await answer.json() : undefined;
		} catch (error) {
			throw new DoorError(error.name === "TimeoutError" ? "late" : "away", String(error));
		}
		if (answer.ok) return read;
		const why = { 401: "key", 403: "key", 429: "busy" }[answer.status] ?? "odd";
		throw new DoorError(why, `HTTP ${answer.status}`);
	}
}

/** What a person reads when it did not work. */
export function inWords(error) {
	return (
		{
			away: "BloodLust is not running.",
			late: "BloodLust does not answer.",
			unsure: "BloodLust does not answer. It may have the link all the same.",
			key: "BloodLust does not know this browser. Enter the key from its settings.",
			busy: "BloodLust is busy. Try again in a moment.",
		}[error.why] ?? `BloodLust could not take it: ${error.message}`
	);
}
