import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
	listen: vi.fn(),
	invoke: vi.fn(),
	minimize: vi.fn(),
	maximize: vi.fn(),
	close: vi.fn(),
	setTitle: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));
vi.mock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({
		minimize: tauri.minimize,
		maximize: tauri.maximize,
		close: tauri.close,
		setTitle: tauri.setTitle,
	}),
}));

import { backend } from "@/lib/backend.ts";
import "@/i18n/i18n.ts";
import { BackendError } from "@/lib/backend-errors.ts";

const bridgeMethods = [
	"isMaximized",
	"onBackButton",
	"leaveApp",
	"printWebview",
	"platform",
	"startupStatus",
	"onWindowMaximized",
	"onUpdateAvailable",
	"onUpdateDownloaded",
	"onUpdateError",
	"onDataChanged",
	"downloadUpdate",
	"installUpdate",
	"takePreferencesImport",
	"confirmPreferencesImport",
	"getOldAppStatus",
	"answerOldAppRemoval",
	"exportBackup",
	"restoreBackup",
	"getSafetyCopy",
	"restoreSafetyCopy",
	"deleteSafetyCopy",
	"closeWindow",
	"maximizeWindow",
	"minimizeWindow",
	"restoreWindow",
	"getAllInventories",
	"getInventoryById",
	"getInventoriesCount",
	"createInventory",
	"updateInventory",
	"adoptDeviceCurrency",
	"deleteInventory",
	"createUser",
	"getUsers",
	"getUserById",
	"getUserByUsername",
	"getUsersCount",
	"signIn",
	"unlockSession",
	"updateUser",
	"deleteUser",
	"getAllProductsPaginated",
	"getAllProducts",
	"getProductById",
	"createProduct",
	"updateProduct",
	"deleteProduct",
	"getAllCustomersPaginated",
	"getAllCustomers",
	"getCustomerById",
	"createCustomer",
	"updateCustomer",
	"deleteCustomer",
	"getAllProvidersPaginated",
	"getAllProviders",
	"getProviderById",
	"createProvider",
	"updateProvider",
	"deleteProvider",
	"getAllProductBatchesPaginated",
	"getAllProductBatches",
	"getProductBatchById",
	"createProductBatch",
	"updateProductBatch",
	"deleteProductBatch",
	"getBatchHistory",
	"getSalePayments",
	"getPurchasePayments",
	"listDataIssues",
	"acknowledgeDataIssue",
	"getConflictSummary",
	"getConflictMarks",
	"listConflicts",
	"listConflictHistory",
	"getConflictHistory",
	"getRecordHistory",
	"getConflict",
	"getUncoveredUnits",
	"previewResolution",
	"resolveConflict",
	"getAllPurchasesPaginated",
	"getAllPurchases",
	"getPurchaseById",
	"createPurchase",
	"updatePurchase",
	"updatePurchaseWithItems",
	"deletePurchase",
	"getAllPurchaseItems",
	"getPurchasesByProviderId",
	"getAllSalesPaginated",
	"getAllSales",
	"getSaleById",
	"createSale",
	"updateSale",
	"updateSaleWithItems",
	"deleteSale",
	"getAllSaleItems",
	"getSalesByCustomerId",
	"getDueFromCustomers",
	"getDueToProviders",
	"getTotalProfit",
	"getTotalPurchasesAmount",
	"getTotalSalesAmount",
	"getAllOverduePayments",
	"getExpiringProducts",
	"getExpiredProducts",
	"getLowStockProducts",
	"getTopUpcomingPayingCustomers",
	"getTopUpcomingPayingProviders",
	"getMonthlyChartData",
	"setWindowTitle",
] as const;

const outOfScopeMethods = [
	"getAllProductsPaginated",
	"getProductById",
	"getProductBatchById",
	"createProduct",
	"updateProduct",
	"deleteProduct",
	"getAllPurchases",
	"getPurchaseById",
	"getAllSales",
	"getSaleById",
] as const;

describe("backend adapter", () => {
	beforeEach(() => vi.clearAllMocks());
	it("owns exactly the legacy bridge methods and the translated window title method", () => {
		expect(Object.keys(backend).sort()).toEqual([...bridgeMethods].sort());
	});

	it("rejects every out-of-scope data method with a translated NOT_IMPLEMENTED error", async () => {
		for (const method of outOfScopeMethods) {
			const invoke = backend[method] as () => Promise<unknown>;
			await expect(invoke()).rejects.toMatchObject({
				code: "NOT_IMPLEMENTED",
				message: "هذه الميزة غير متاحة بعد",
			});
		}
	});

	it("wraps successful generated command results in the legacy response shape", async () => {
		const user = {
			id: "u1",
			firstname: "Ada",
			createdAt: "2026-01-01T00:00:00.000Z",
		};
		tauri.invoke.mockResolvedValueOnce(user);

		await expect(backend.signIn("ada", "secret")).resolves.toEqual({
			success: true,
			data: user,
		});
		expect(tauri.invoke).toHaveBeenCalledWith(
			"sign_in",
			{ username: "ada", password: "secret" },
			undefined,
		);
	});

	it("wires dashboard methods to their generated commands with their result shapes", async () => {
		const inventoryId = "inventory-1";
		const results = [
			125,
			80,
			30,
			12,
			8,
			{ totalRemainingAmount: 20, count: 2 },
			[
				{
					name: "Tea",
					expirationDate: "2026-12-11T00:00:00.000Z",
					quantity: 3,
				},
			],
			[
				{
					name: "Coffee",
					expirationDate: "2026-12-09T00:00:00.000Z",
					quantity: 1,
					daysSinceExpiry: 1,
				},
			],
			[{ name: "Rice", totalQuantity: 4 }],
			[
				{
					name: "Ada Lovelace",
					phone: null,
					payDueDate: "2026-12-11T00:00:00.000Z",
					amountDue: 5,
					overdue: false,
				},
			],
			[
				{
					name: "Supplier",
					phone: "123",
					payDueDate: "2026-12-09T00:00:00.000Z",
					amountDue: 7,
					overdue: true,
				},
			],
			[{ month: "2026-12", sales: 50, purchases: 20, profit: 10 }],
		];
		for (const result of results) tauri.invoke.mockResolvedValueOnce(result);

		const actual = await Promise.all([
			backend.getTotalSalesAmount(inventoryId),
			backend.getTotalPurchasesAmount(inventoryId),
			backend.getTotalProfit(inventoryId),
			backend.getDueFromCustomers(inventoryId),
			backend.getDueToProviders(inventoryId),
			backend.getAllOverduePayments(inventoryId),
			backend.getExpiringProducts(inventoryId, 30),
			backend.getExpiredProducts(inventoryId),
			backend.getLowStockProducts(inventoryId, 5),
			backend.getTopUpcomingPayingCustomers(inventoryId),
			backend.getTopUpcomingPayingProviders(inventoryId),
			backend.getMonthlyChartData(inventoryId),
		]);

		expect(actual).toEqual(results.map((data) => ({ success: true, data })));
		const expectedCommands = [
			["get_total_sales_amount", { inventoryId }],
			["get_total_purchases_amount", { inventoryId }],
			["get_total_profit", { inventoryId }],
			["get_due_from_customers", { inventoryId }],
			["get_due_to_providers", { inventoryId }],
			["get_all_overdue_payments", { inventoryId }],
			["get_expiring_products", { inventoryId, days: 30 }],
			["get_expired_products", { inventoryId }],
			["get_low_stock_products", { inventoryId, threshold: 5 }],
			["get_top_upcoming_paying_customers", { inventoryId }],
			["get_top_upcoming_paying_providers", { inventoryId }],
			["get_monthly_chart_data", { inventoryId }],
		] as const;
		expectedCommands.forEach(([command, args], index) => {
			expect(tauri.invoke).toHaveBeenNthCalledWith(
				index + 1,
				command,
				args,
				undefined,
			);
		});
	});

	it("maps rejected AppErrors and unknown command failures to translated BackendErrors", async () => {
		tauri.invoke.mockRejectedValueOnce({
			code: "USERNAME_TAKEN",
			detail: null,
		});
		await expect(
			backend.createUser(
				{
					firstname: "A",
					lastname: "B",
					username: "ada",
					password: "secret",
				},
				null,
			),
		).rejects.toMatchObject({
			code: "USERNAME_TAKEN",
			message: new BackendError("USERNAME_TAKEN").message,
		});

		tauri.invoke.mockRejectedValueOnce("missing permission");
		await expect(backend.getUsersCount()).rejects.toMatchObject({
			code: "INTERNAL",
			message: new BackendError("INTERNAL").message,
		});
	});

	it("preserves detail from a rejected backend command", async () => {
		tauri.invoke.mockRejectedValueOnce({
			code: "INSUFFICIENT_STOCK",
			detail: "p1:7",
		});

		await expect(backend.signIn("ada", "secret")).rejects.toMatchObject({
			code: "INSUFFICIENT_STOCK",
			detail: "p1:7",
		});
	});

	it.each([
		[
			"getAllProductBatchesPaginated",
			"get_product_batches_paginated",
			[
				"inventory-1",
				{
					page: 2,
					sort: "quantity",
					direction: "desc",
					filter: { quantity: 0 },
				},
			],
			{
				inventoryId: "inventory-1",
				params: {
					page: 2,
					sort: "quantity",
					direction: "desc",
					filter: { quantity: 0 },
				},
			},
		],
		[
			"getAllProductBatches",
			"get_product_batches",
			["inventory-1"],
			{ inventoryId: "inventory-1" },
		],
		[
			"getAllProducts",
			"get_products",
			["inventory-1"],
			{ inventoryId: "inventory-1" },
		],
		[
			"createProductBatch",
			"create_product_batch",
			["inventory-1", { quantity: 4, productId: "p1" }],
			{ inventoryId: "inventory-1", input: { quantity: 4, productId: "p1" } },
		],
		[
			"updateProductBatch",
			"update_product_batch",
			["batch-1", { quantity: 4, id: "batch-1" }],
			{ id: "batch-1", input: { quantity: 4, id: "batch-1" } },
		],
		[
			"deleteProductBatch",
			"delete_product_batch",
			["batch-1"],
			{ id: "batch-1" },
		],
		[
			"getAllCustomersPaginated",
			"get_customers_paginated",
			[
				"inventory-1",
				{ page: 2, sort: "phone", direction: "desc", filter: { phone: "010" } },
			],
			{
				inventoryId: "inventory-1",
				params: {
					page: 2,
					sort: "phone",
					direction: "desc",
					filter: { phone: "010" },
				},
			},
		],
		[
			"getAllCustomers",
			"get_customers",
			["inventory-1"],
			{ inventoryId: "inventory-1" },
		],
		[
			"getCustomerById",
			"get_customer_by_id",
			["customer-1"],
			{ id: "customer-1" },
		],
		[
			"createCustomer",
			"create_customer",
			[
				"inventory-1",
				{
					firstname: "Ada",
					lastname: "Lovelace",
					phone: "0100",
					address: "London",
				},
			],
			{
				inventoryId: "inventory-1",
				input: {
					firstname: "Ada",
					lastname: "Lovelace",
					phone: "0100",
					address: "London",
				},
			},
		],
		[
			"updateCustomer",
			"update_customer",
			[
				"customer-1",
				{
					firstname: "Ada",
					lastname: "Lovelace",
					phone: "0100",
					address: "London",
				},
			],
			{
				id: "customer-1",
				input: {
					firstname: "Ada",
					lastname: "Lovelace",
					phone: "0100",
					address: "London",
				},
			},
		],
		["deleteCustomer", "delete_customer", ["customer-1"], { id: "customer-1" }],
		[
			"getAllProvidersPaginated",
			"get_providers_paginated",
			[
				"inventory-1",
				{ page: 2, sort: "phone", direction: "asc", filter: { phone: "010" } },
			],
			{
				inventoryId: "inventory-1",
				params: {
					page: 2,
					sort: "phone",
					direction: "asc",
					filter: { phone: "010" },
				},
			},
		],
		[
			"getAllProviders",
			"get_providers",
			["inventory-1"],
			{ inventoryId: "inventory-1" },
		],
		[
			"getProviderById",
			"get_provider_by_id",
			["provider-1"],
			{ id: "provider-1" },
		],
		[
			"createProvider",
			"create_provider",
			["inventory-1", { name: "Supplier", phone: "0100", address: "Cairo" }],
			{
				inventoryId: "inventory-1",
				input: { name: "Supplier", phone: "0100", address: "Cairo" },
			},
		],
		[
			"updateProvider",
			"update_provider",
			["provider-1", { name: "Supplier", phone: "0100", address: "Cairo" }],
			{
				id: "provider-1",
				input: { name: "Supplier", phone: "0100", address: "Cairo" },
			},
		],
		["deleteProvider", "delete_provider", ["provider-1"], { id: "provider-1" }],
		[
			"createPurchase",
			"create_purchase",
			[
				"inventory-1",
				{
					userId: "u1",
					paidAmount: 0,
					date: "2026-01-01T00:00:00.000Z",
					payDueDate: "2026-01-02T00:00:00.000Z",
					products: [],
				},
			],
			{
				inventoryId: "inventory-1",
				input: {
					userId: "u1",
					paidAmount: 0,
					date: "2026-01-01T00:00:00.000Z",
					payDueDate: "2026-01-02T00:00:00.000Z",
					products: [],
				},
			},
		],
		[
			"createInventory",
			"create_inventory",
			["Main", "SAR", "u1"],
			{ name: "Main", currency: "SAR", userId: "u1" },
		],
		[
			"updateInventory",
			"update_inventory",
			["inventory-1", "Main", null, "u1"],
			{ id: "inventory-1", name: "Main", currency: null, userId: "u1" },
		],
		[
			"createUser",
			"create_user",
			[{ username: "ada" }, null],
			{ user: { username: "ada" }, userId: null },
		],
		[
			"createUser",
			"create_user",
			[{ username: "ada" }, "u1"],
			{ user: { username: "ada" }, userId: "u1" },
		],
		[
			"updateUser",
			"update_user",
			["user-1", { firstname: "Ada" }, "u1"],
			{ id: "user-1", data: { firstname: "Ada" }, userId: "u1" },
		],
		[
			"deleteUser",
			"delete_user",
			["user-1", "u1"],
			{ id: "user-1", userId: "u1" },
		],
		[
			"createCustomer",
			"create_customer",
			["inventory-1", { phone: "0100" }, "u1"],
			{ inventoryId: "inventory-1", input: { phone: "0100" }, userId: "u1" },
		],
		[
			"updateCustomer",
			"update_customer",
			["customer-1", { phone: "0100" }, "u1"],
			{ id: "customer-1", input: { phone: "0100" }, userId: "u1" },
		],
		[
			"deleteCustomer",
			"delete_customer",
			["customer-1", "u1"],
			{ id: "customer-1", userId: "u1" },
		],
		[
			"createProvider",
			"create_provider",
			["inventory-1", { phone: "0100" }, "u1"],
			{ inventoryId: "inventory-1", input: { phone: "0100" }, userId: "u1" },
		],
		[
			"updateProvider",
			"update_provider",
			["provider-1", { phone: "0100" }, "u1"],
			{ id: "provider-1", input: { phone: "0100" }, userId: "u1" },
		],
		[
			"deleteProvider",
			"delete_provider",
			["provider-1", "u1"],
			{ id: "provider-1", userId: "u1" },
		],
	] as const)(
		"%s invokes %s with the contract arguments",
		async (method, command, args, payload) => {
			tauri.invoke.mockResolvedValueOnce("result");
			const invokeMethod = backend[method] as (
				...args: unknown[]
			) => Promise<unknown>;

			await expect(invokeMethod(...args)).resolves.toEqual({
				success: true,
				data: "result",
			});
			expect(tauri.invoke).toHaveBeenCalledWith(command, payload, undefined);
		},
	);

	it("sends the device currency with adopt_device_currency", async () => {
		tauri.invoke.mockResolvedValueOnce(null);

		await backend.adoptDeviceCurrency("SAR");

		expect(tauri.invoke).toHaveBeenCalledWith(
			"adopt_device_currency",
			{ currency: "SAR" },
			undefined,
		);
	});

	it("sends the acting user with delete_inventory", async () => {
		tauri.invoke.mockResolvedValueOnce(null);

		await backend.deleteInventory("inventory-1", "u1");

		expect(tauri.invoke).toHaveBeenCalledWith(
			"delete_inventory",
			{ id: "inventory-1", userId: "u1" },
			undefined,
		);
	});

	it("maps PHONE_CONFLICT from customer and provider commands to BackendError", async () => {
		tauri.invoke.mockRejectedValueOnce({
			code: "PHONE_CONFLICT",
			detail: null,
		});

		await expect(
			backend.createCustomer(
				"inventory-1",
				{
					firstname: "Ada",
					lastname: "Lovelace",
				},
				"u1",
			),
		).rejects.toMatchObject({
			code: "PHONE_CONFLICT",
			message: new BackendError("PHONE_CONFLICT").message,
		});
	});

	it("routes every generated command through the backend adapter", async () => {
		const source = readFileSync(
			new URL("../../../src/lib/bindings.ts", import.meta.url),
			"utf8",
		);
		const commandsBlock =
			source.split("export const commands = {")[1]?.split("\n};")[0] ?? "";
		const methodNames = [
			...commandsBlock.matchAll(/^\s*([A-Za-z][A-Za-z0-9]*):/gm),
		].map((match) => match[1]);
		expect(methodNames.length).toBeGreaterThan(0);
		// `getUpdateStatus` is used inside the update subscriptions (status replay), not exposed on its own.
		// `leaveApp` does nothing on Windows; the phone case is tested separately below.
		const internalOnlyCommands = new Set([
			"getUpdateStatus",
			"leaveApp",
			"printWebview",
		]);
		const adapterNames: Record<string, string> = {
			getCustomersPaginated: "getAllCustomersPaginated",
			getCustomers: "getAllCustomers",
			getProvidersPaginated: "getAllProvidersPaginated",
			getProviders: "getAllProviders",
			getProductBatchesPaginated: "getAllProductBatchesPaginated",
			getProductBatches: "getAllProductBatches",
			getProducts: "getAllProducts",
			getPurchasesPaginated: "getAllPurchasesPaginated",
			getPurchaseItems: "getAllPurchaseItems",
			getProviderPurchases: "getPurchasesByProviderId",
			getSalesPaginated: "getAllSalesPaginated",
			getSaleItems: "getAllSaleItems",
			getCustomerSales: "getSalesByCustomerId",
		};
		for (const name of methodNames) {
			if (internalOnlyCommands.has(name)) continue;
			tauri.invoke.mockResolvedValueOnce(null);
			const adapterName = adapterNames[name] ?? name;
			const method = backend[adapterName as keyof typeof backend] as (
				...args: never[]
			) => unknown;
			const result = method();
			await Promise.resolve(result);
			expect(tauri.invoke).toHaveBeenCalled();
			tauri.invoke.mockClear();
		}
	});

	it("leaveApp does nothing on Windows and calls leave_app on a phone", async () => {
		await backend.leaveApp();
		expect(tauri.invoke).not.toHaveBeenCalled();

		vi.stubEnv("TAURI_ENV_PLATFORM", "android");
		try {
			tauri.invoke.mockResolvedValueOnce(null);
			await backend.leaveApp();
			expect(tauri.invoke).toHaveBeenCalledWith(
				"leave_app",
				undefined,
				undefined,
			);
		} finally {
			vi.unstubAllEnvs();
		}
	});

	it("printWebview is a no-op on Windows and routes the invoice details on mobile", async () => {
		const args = {
			jobName: "Sale Details",
			header: "Sale Details · Ada · 12/13/2026",
			pageLabels: { prefix: "Page ", middle: " of ", suffix: "" },
		};
		await expect(backend.printWebview(args)).resolves.toBe("started");
		expect(tauri.invoke).not.toHaveBeenCalled();

		vi.stubEnv("TAURI_ENV_PLATFORM", "ios");
		try {
			tauri.invoke.mockResolvedValueOnce(undefined);
			await expect(backend.printWebview(args)).resolves.toBe("started");
			expect(tauri.invoke).toHaveBeenCalledWith(
				"print_webview",
				args,
				undefined,
			);
		} finally {
			vi.unstubAllEnvs();
		}
	});

	it.each([
		["platform", "platform"],
		["startupStatus", "startup_status"],
		["isMaximized", "is_maximized"],
		["restoreWindow", "restore_window"],
	] as const)(
		"%s invokes the %s generated command",
		async (method, command) => {
			tauri.invoke.mockResolvedValueOnce(
				method === "platform"
					? "linux"
					: method === "startupStatus"
						? { status: "ready" }
						: false,
			);
			const result = backend[method]();
			await Promise.resolve(result);
			expect(tauri.invoke).toHaveBeenCalledWith(command, undefined, undefined);
		},
	);

	describe("updates", () => {
		type Handler = (event: { payload?: unknown }) => void;
		const handlers = new Map<string, Handler>();
		// The adapter keeps one native subscription per event in module state, so each test gets a fresh module.
		let fresh: typeof backend;
		beforeEach(async () => {
			vi.resetModules();
			fresh = (await import("@/lib/backend.ts")).backend;
			handlers.clear();
			tauri.listen.mockImplementation(
				async (event: string, callback: Handler) => {
					handlers.set(event, callback);
					return vi.fn();
				},
			);
		});

		it("subscribes to update-available and calls back when the event arrives", async () => {
			tauri.invoke.mockResolvedValueOnce("idle");
			const callback = vi.fn();
			fresh.onUpdateAvailable(callback);
			await vi.waitFor(() =>
				expect(handlers.has("update-available")).toBe(true),
			);
			expect(callback).not.toHaveBeenCalled();
			handlers.get("update-available")?.({ payload: null });
			expect(callback).toHaveBeenCalledTimes(1);
		});

		it("replays an available update to a subscriber that arrives late", async () => {
			tauri.invoke.mockResolvedValueOnce("available");
			const callback = vi.fn();
			fresh.onUpdateAvailable(callback);
			await vi.waitFor(() => expect(callback).toHaveBeenCalledTimes(1));
			expect(tauri.invoke).toHaveBeenCalledWith(
				"get_update_status",
				undefined,
				undefined,
			);
		});

		it("replays a downloaded update to a late update-downloaded subscriber only", async () => {
			tauri.invoke.mockResolvedValue("downloaded");
			const available = vi.fn();
			const downloaded = vi.fn();
			fresh.onUpdateAvailable(available);
			fresh.onUpdateDownloaded(downloaded);
			await vi.waitFor(() => expect(downloaded).toHaveBeenCalledTimes(1));
			expect(available).not.toHaveBeenCalled();
			tauri.invoke.mockReset();
		});

		it("does not replay anything when the status check fails", async () => {
			tauri.invoke.mockRejectedValueOnce(new Error("not a webview"));
			const callback = vi.fn();
			fresh.onUpdateAvailable(callback);
			await vi.waitFor(() =>
				expect(handlers.has("update-available")).toBe(true),
			);
			await Promise.resolve();
			expect(callback).not.toHaveBeenCalled();
		});

		it("passes the typed update-error payload to the subscriber", async () => {
			const callback = vi.fn();
			fresh.onUpdateError(callback);
			await vi.waitFor(() => expect(handlers.has("update-error")).toBe(true));
			handlers.get("update-error")?.({ payload: { stage: "download" } });
			expect(callback).toHaveBeenCalledWith({ stage: "download" });
		});

		it("subscribes to each native event once, however often the app subscribes", async () => {
			tauri.invoke.mockResolvedValue("idle");
			const first = vi.fn();
			const second = vi.fn();
			fresh.onUpdateError(first);
			fresh.onUpdateError(second);
			await vi.waitFor(() => expect(handlers.has("update-error")).toBe(true));
			expect(
				tauri.listen.mock.calls.filter(([name]) => name === "update-error"),
			).toHaveLength(1);
			handlers.get("update-error")?.({ payload: { stage: "install" } });
			expect(first).not.toHaveBeenCalled();
			expect(second).toHaveBeenCalledTimes(1);
			tauri.invoke.mockReset();
		});

		it.each([
			["downloadUpdate", "download_update"],
			["installUpdate", "install_update"],
		] as const)("%s invokes the %s command", async (method, command) => {
			tauri.invoke.mockResolvedValueOnce(undefined);
			fresh[method]();
			await Promise.resolve();
			expect(tauri.invoke).toHaveBeenCalledWith(command, undefined, undefined);
		});
	});

	describe("hand-over", () => {
		it("takePreferencesImport returns the backend result", async () => {
			tauri.invoke.mockResolvedValueOnce({ kind: "none" });
			await expect(backend.takePreferencesImport()).resolves.toEqual({
				kind: "none",
			});
			expect(tauri.invoke).toHaveBeenCalledWith(
				"take_preferences_import",
				undefined,
				undefined,
			);
		});

		it("confirmPreferencesImport invokes its command", async () => {
			tauri.invoke.mockResolvedValueOnce(null);
			await backend.confirmPreferencesImport();
			expect(tauri.invoke).toHaveBeenCalledWith(
				"confirm_preferences_import",
				undefined,
				undefined,
			);
		});

		it("getOldAppStatus returns the backend status", async () => {
			tauri.invoke.mockResolvedValueOnce({
				installed: true,
				offerAnswered: false,
			});
			await expect(backend.getOldAppStatus()).resolves.toEqual({
				installed: true,
				offerAnswered: false,
			});
		});

		it("answerOldAppRemoval sends the answer and returns the result", async () => {
			tauri.invoke.mockResolvedValueOnce("removed");
			await expect(backend.answerOldAppRemoval(true)).resolves.toBe("removed");
			expect(tauri.invoke).toHaveBeenCalledWith(
				"answer_old_app_removal",
				{ accept: true },
				undefined,
			);
		});

		it("turns a backend error into a BackendError", async () => {
			tauri.invoke.mockRejectedValueOnce({ code: "INTERNAL" });
			await expect(backend.takePreferencesImport()).rejects.toBeInstanceOf(
				BackendError,
			);
		});
	});

	it("subscribes to window-maximized events and forwards the boolean payload", async () => {
		let handler: ((event: { payload: boolean }) => void) | undefined;
		tauri.listen.mockImplementation(
			async (_event: string, callback: typeof handler) => {
				handler = callback as typeof handler;
				return vi.fn();
			},
		);
		const callback = vi.fn();

		backend.onWindowMaximized(callback);
		await Promise.resolve();
		handler?.({ payload: true });

		expect(tauri.listen).toHaveBeenCalledWith(
			"window-maximized",
			expect.any(Function),
		);
		expect(callback).toHaveBeenCalledWith(true);
	});

	it.each([
		["minimizeWindow", "minimize"],
		["maximizeWindow", "maximize"],
		["closeWindow", "close"],
		["setWindowTitle", "setTitle"],
	] as const)("%s calls the Tauri %s API", async (method, apiMethod) => {
		const result =
			method === "setWindowTitle"
				? backend.setWindowTitle("Window title")
				: backend[method]();
		await Promise.resolve(result);
		expect(tauri[apiMethod]).toHaveBeenCalledOnce();
	});

	it("declares every used Tauri window and event permission", () => {
		const capability = JSON.parse(
			readFileSync(
				new URL("../../../src-tauri/capabilities/main.json", import.meta.url),
				"utf8",
			),
		) as { permissions: string[] };
		expect(capability.permissions).toEqual(
			expect.arrayContaining([
				"core:window:allow-start-dragging",
				"core:window:allow-internal-toggle-maximize",
				"core:window:allow-minimize",
				"core:window:allow-maximize",
				"core:window:allow-close",
				"core:window:allow-set-title",
				"core:event:allow-listen",
				"core:event:allow-unlisten",
			]),
		);
	});

	it("swallows Tauri API failures outside a Tauri webview", async () => {
		tauri.minimize.mockRejectedValueOnce(new Error("not in Tauri"));
		tauri.listen.mockRejectedValueOnce(new Error("not in Tauri"));
		tauri.close.mockImplementationOnce(() => {
			throw new Error("not in Tauri");
		});
		expect(() => backend.minimizeWindow()).not.toThrow();
		expect(() => backend.closeWindow()).not.toThrow();
		backend.onWindowMaximized(vi.fn());
		await new Promise((resolve) => setTimeout(resolve, 0));
	});

	it("creates typed backend errors", () => {
		expect(new BackendError("NOT_IMPLEMENTED")).toBeInstanceOf(Error);
	});
});
