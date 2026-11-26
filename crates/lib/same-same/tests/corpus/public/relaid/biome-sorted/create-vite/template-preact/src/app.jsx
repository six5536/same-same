import { useState } from "preact/hooks";
import heroImg from "./assets/hero.png";
import preactLogo from "./assets/preact.svg";
import viteLogo from "./assets/vite.svg";
import "./app.css";

export function App() {
	const [count, setCount] = useState(0);

	return (
		<>
			<section id="center">
				<div class="hero">
					<img alt="" class="base" height="179" src={heroImg} width="170" />
					<img alt="Preact logo" class="framework" src={preactLogo} />
					<img alt="Vite logo" class="vite" src={viteLogo} />
				</div>
				<div>
					<h1>Get started</h1>
					<p>
						Edit <code>src/app.jsx</code> and save to test <code>HMR</code>
					</p>
				</div>
				<button
					class="counter"
					onClick={() => setCount((count) => count + 1)}
					type="button"
				>
					Count is {count}
				</button>
			</section>

			<div class="ticks"></div>

			<section id="next-steps">
				<div id="docs">
					<svg aria-hidden="true" class="icon" role="presentation">
						<use href="/icons.svg#documentation-icon"></use>
					</svg>
					<h2>Documentation</h2>
					<p>Your questions, answered</p>
					<ul>
						<li>
							<a href="https://vite.dev/" target="_blank">
								<img alt="" class="logo" src={viteLogo} />
								Explore Vite
							</a>
						</li>
						<li>
							<a href="https://preactjs.com/" target="_blank">
								<img alt="" class="button-icon" src={preactLogo} />
								Learn more
							</a>
						</li>
					</ul>
				</div>
				<div id="social">
					<svg aria-hidden="true" class="icon" role="presentation">
						<use href="/icons.svg#social-icon"></use>
					</svg>
					<h2>Connect with us</h2>
					<p>Join the Vite community</p>
					<ul>
						<li>
							<a href="https://github.com/vitejs/vite" target="_blank">
								<svg aria-hidden="true" class="button-icon" role="presentation">
									<use href="/icons.svg#github-icon"></use>
								</svg>
								GitHub
							</a>
						</li>
						<li>
							<a href="https://chat.vite.dev/" target="_blank">
								<svg aria-hidden="true" class="button-icon" role="presentation">
									<use href="/icons.svg#discord-icon"></use>
								</svg>
								Discord
							</a>
						</li>
						<li>
							<a href="https://x.com/vite_js" target="_blank">
								<svg aria-hidden="true" class="button-icon" role="presentation">
									<use href="/icons.svg#x-icon"></use>
								</svg>
								X.com
							</a>
						</li>
						<li>
							<a href="https://bsky.app/profile/vite.dev" target="_blank">
								<svg aria-hidden="true" class="button-icon" role="presentation">
									<use href="/icons.svg#bluesky-icon"></use>
								</svg>
								Bluesky
							</a>
						</li>
					</ul>
				</div>
			</section>

			<div class="ticks"></div>
			<section id="spacer"></section>
		</>
	);
}
