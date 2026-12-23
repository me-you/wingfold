// The Worker file of `<script lang="ts" worker>` components when the build writes worker
// files (Kit): pages whose Content-Security-Policy allows workers from 'self' only can use it.
import { workerMain } from "./worker-main.ts";

workerMain();
