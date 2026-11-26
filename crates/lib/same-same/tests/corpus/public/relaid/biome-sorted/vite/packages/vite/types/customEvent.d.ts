import type {
	ErrorPayload,
	FullReloadPayload,
	PrunePayload,
	UpdatePayload,
} from "./hmrPayload.js";

export interface CustomEventMap {
	"vite:afterUpdate": UpdatePayload;
	"vite:beforeFullReload": FullReloadPayload;
	"vite:beforePrune": PrunePayload;
	// client events
	"vite:beforeUpdate": UpdatePayload;
	/** @internal */
	"vite:bundled-dev:reload-needed": { reason: string };
	/** @internal */
	"vite:client-connected": { clientId: string };

	// server events
	"vite:client:connect": undefined;
	"vite:client:disconnect": undefined;
	"vite:error": ErrorPayload;
	/** @internal */
	"vite:forward-console": ForwardConsolePayload;
	"vite:invalidate": InvalidatePayload;
	"vite:ws:connect": WebSocketConnectionPayload;
	"vite:ws:disconnect": WebSocketConnectionPayload;
}

export interface WebSocketConnectionPayload {
	/**
	 * @experimental
	 * We expose this instance experimentally to see potential usage.
	 * This might be removed in the future if we didn't find reasonable use cases.
	 * If you find this useful, please open an issue with details so we can discuss and make it stable API.
	 */
	// eslint-disable-next-line n/no-unsupported-features/node-builtins
	webSocket: WebSocket;
}

export interface InvalidatePayload {
	/** Module URL of the first module that invalidated the update */
	firstInvalidatedBy: string;
	message: string | undefined;
	/** Module URL of the invalidated module */
	path: string;
}

export type ForwardConsolePayload =
	| {
			type: "error";
			data: {
				name: string;
				message: string;
				stack?: string;
			};
	  }
	| {
			type: "unhandled-rejection";
			data: {
				name: string;
				message: string;
				stack?: string;
			};
	  }
	| {
			type: "log";
			data: {
				level: string;
				message: string;
			};
	  };

/**
 * provides types for payloads of built-in Vite events
 */
export type InferCustomEventPayload<T extends string> =
	T extends keyof CustomEventMap ? CustomEventMap[T] : any;

/**
 * provides types for names of built-in Vite events
 */
export type CustomEventName = keyof CustomEventMap | (string & {});
