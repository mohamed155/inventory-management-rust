import type { IpcResponse } from "./ipc.ts";
import { commands, events } from "./bindings.ts";
import { isMobileEnv } from "./platform-env.ts";
import type {
	CustomerInput_Deserialize as CustomerInput,
	CustomerListParams_Deserialize as CustomerListParams,
	CustomerPick,
	Customer_Serialize as CustomerDto,
	BatchWithProduct_Serialize as BatchWithProductDto,
	ExpiredBatch,
	ExpiringBatch,
	Inventory as InventoryBinding,
	NewUser,
	LowStockProduct,
	MonthlyPoint,
	OverduePayments,
	Page as IpcPage,
	PurchaseInput_Deserialize as PurchaseInput,
	PurchaseListParams_Deserialize as PurchaseListParams,
	PurchaseRow as PurchaseRowDto,
	PurchasePaymentInput as PurchasePaymentInput,
	Purchase as PurchaseDto,
	PurchaseItemRow_Serialize as PurchaseItemRowDto,
	ProviderPurchase as ProviderPurchaseDto,
	ProductBatchInput_Deserialize as ProductBatchInput,
	ProductBatchListParams_Deserialize as ProductBatchListParams,
	ProductBatch_Serialize as ProductBatchDto,
	ProductPick,
	PlatformValue,
	StartupStatus,
	ProviderInput_Deserialize as ProviderInput,
	ProviderListParams_Deserialize as ProviderListParams,
	ProviderPick,
	Provider_Serialize as ProviderDto,
	SafeUser,
	SaleInput_Deserialize as SaleInput,
	SaleListParams_Deserialize as SaleListParams,
	SaleRow as SaleRowDto,
	SalePaymentInput as SalePaymentInput,
	Sale as SaleDto,
	SaleItemRow_Serialize as SaleItemRowDto,
	CustomerSale as CustomerSaleDto,
	AdminCredentials,
	BackupOutcome,
	RestoreCommandOutcome,
	SafetyCopyInfo,
	StockRow_Serialize as StockRowDto,
	UserUpdate,
	UpcomingPayment_Serialize as UpcomingPaymentDto,
	BatchMovement_Serialize as BatchMovementDto,
	DataIssue_Serialize as DataIssueDto,
	PaymentRecord_Serialize as PaymentRecordDto,
	RecordRef,
	ConflictSummary,
	ConflictMark,
	Choice_Deserialize as ConflictChoice,
	ConflictDetails_Serialize as ConflictDetails,
	ConflictFilter_Deserialize as ConflictFilter,
	ConflictListItem_Serialize as ConflictListItem,
	HistoryDetails_Serialize as HistoryDetails,
	HistoryItem_Serialize as HistoryItem,
	HistoryPage_Serialize as HistoryPage,
	ResolutionPreview_Serialize as ResolutionPreview,
} from "./bindings.ts";
// Spec 012: the types of the conflict contract (contracts/ipc-and-ui.md "Types").
export type {
	Choice_Deserialize as ConflictChoice,
	ChoiceOption_Serialize as ChoiceOption,
	ChoiceTarget_Serialize as ChoiceTarget,
	CloseReason,
	CoverInput,
	ConflictDetails_Serialize as ConflictDetails,
	ConflictFilter_Deserialize as ConflictFilter,
	ConflictListItem_Serialize as ConflictListItem,
	ConflictMark,
	ConflictState,
	ConflictSummary,
	DeleteCount,
	DeviceKind,
	DeviceLabel_Serialize as DeviceLabel,
	FigureChange_Serialize as FigureChange,
	Figure_Serialize as Figure,
	HistoryDetails_Serialize as HistoryDetails,
	HistoryItem_Serialize as HistoryItem,
	HistoryPage_Serialize as HistoryPage,
	HistorySource,
	LineValue,
	Maker_Serialize as Maker,
	Problem,
	ProblemCode,
	RecordFigures_Serialize as RecordFigures,
	ResolutionPreview_Serialize as ResolutionPreview,
	SideValue_Serialize as SideValue,
	Side_Serialize as Side,
} from "./bindings.ts";
export type {
	RecordRef,
	AdminCredentials,
	BackupOutcome,
	AppError,
	CustomerInput_Deserialize as CustomerInput,
	CustomerListParams_Deserialize as CustomerListParams,
	CustomerPick,
	Customer_Serialize as CustomerDto,
	BatchWithProduct_Serialize as BatchWithProductDto,
	ExpiredBatch,
	ExpiringBatch,
	ErrorCode,
	Inventory as InventoryDto,
	NewUser,
	LowStockProduct,
	MonthlyPoint,
	OverduePayments,
	Page as IpcPage,
	PurchaseInput_Deserialize as PurchaseInput,
	PurchaseListParams_Deserialize as PurchaseListParams,
	PurchaseRow as PurchaseRowDto,
	PurchaseStatus,
	PurchasePaymentInput as PurchasePaymentInput,
	Purchase as PurchaseDto,
	PurchaseItemRow_Serialize as PurchaseItemRowDto,
	ProviderPurchase as ProviderPurchaseDto,
	ProductBatchInput_Deserialize as ProductBatchInput,
	ProductBatchListParams_Deserialize as ProductBatchListParams,
	ProductBatch_Serialize as ProductBatchDto,
	ProductPick,
	PlatformValue,
	RestoreCommandOutcome,
	SafetyCopyInfo,
	ProviderInput_Deserialize as ProviderInput,
	ProviderListParams_Deserialize as ProviderListParams,
	ProviderPick,
	Provider_Serialize as ProviderDto,
	SafeUser,
	SaleInput_Deserialize as SaleInput,
	SaleListParams_Deserialize as SaleListParams,
	SaleRow as SaleRowDto,
	SaleStatus,
	SalePaymentInput as SalePaymentInput,
	Sale as SaleDto,
	SaleItemRow_Serialize as SaleItemRowDto,
	CustomerSale as CustomerSaleDto,
	StockRow_Serialize as StockRowDto,
	UserUpdate,
	UpcomingPayment_Serialize as UpcomingPaymentDto,
	BatchMovement_Serialize as BatchMovementDto,
	DataIssue_Serialize as DataIssueDto,
	PaymentRecord_Serialize as PaymentRecordDto,
} from "./bindings.ts";
export type { SaleSort } from "./bindings.ts";
export type Inventory = Omit<InventoryBinding, "createdAt" | "updatedAt"> & {
	createdAt: Date;
	updatedAt: Date;
};
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { BackendError, isBackendErrorCode } from "./backend-errors.ts";
import type { DataParams } from "@/models/params.ts";
import type { Purchase as LegacyPurchase } from "../../generated/prisma/browser.ts";
import type {
	Product,
	ProductBatch,
	Sale,
} from "../../generated/prisma/browser.ts";
import type { ProductWhereInput } from "../../generated/prisma/models/Product.ts";
import type {
	ColorToken,
	CurrencyCode,
	DateFormatPattern,
	PurchaseSaleEditMode,
} from "@/store/settings.store.ts";

export type ImportedPreferences = {
	lang: "en" | "ar";
	settings: {
		primaryColor: ColorToken;
		currency: CurrencyCode;
		dateFormat: DateFormatPattern;
		expiryWarningDays: number;
		lowStockThreshold: number;
		purchaseSaleEditMode: PurchaseSaleEditMode;
	};
	activeInventoryId: string | null;
};

export type PreferencesImport =
	{ kind: "none" } | { kind: "apply"; preferences: ImportedPreferences };

export type OldAppStatus = { installed: boolean; offerAnswered: boolean };
export type OldAppRemoval = "declined" | "removed" | "cancelled" | "failed";

export interface BackendApi {
	setWindowTitle: (title: string) => void;
	platform: () => Promise<PlatformValue>;
	/** Spec 009: where startup stands; phones wait for `ready` before showing the app. */
	startupStatus: () => Promise<StartupStatus>;
	onBackButton: (handler: () => void) => () => void;
	leaveApp: () => Promise<void>;
	printWebview: (args: PrintWebviewArgs) => Promise<"started" | "failed">;
	exportBackup: (
		admin: AdminCredentials,
		backupPassword: string,
	) => Promise<IpcResponse<BackupOutcome>>;
	restoreBackup: (
		admin: AdminCredentials | null,
		backupPassword: string,
	) => Promise<IpcResponse<RestoreCommandOutcome>>;
	getSafetyCopy: () => Promise<IpcResponse<SafetyCopyInfo | null>>;
	restoreSafetyCopy: (
		admin: AdminCredentials,
	) => Promise<IpcResponse<RestoreCommandOutcome>>;
	deleteSafetyCopy: (admin: AdminCredentials) => Promise<IpcResponse<void>>;

	// window properties
	isMaximized: () => Promise<boolean>;
	onWindowMaximized: (callback: (isMaximized: boolean) => void) => void;
	onUpdateAvailable: (callback: () => void) => void;
	onUpdateDownloaded: (callback: () => void) => void;
	onUpdateError: (
		callback: (payload: { stage: "download" | "install" }) => void,
	) => void;
	/** Spec 011: received changes altered these records; an empty list means everything. */
	onDataChanged: (listener: (records: RecordRef[]) => void) => () => void;
	downloadUpdate: () => void;
	installUpdate: () => void;
	takePreferencesImport: () => Promise<PreferencesImport>;
	confirmPreferencesImport: () => Promise<void>;
	getOldAppStatus: () => Promise<OldAppStatus>;
	answerOldAppRemoval: (accept: boolean) => Promise<OldAppRemoval>;

	// window actions
	closeWindow: () => void;
	maximizeWindow: () => void;
	minimizeWindow: () => void;
	restoreWindow: () => void;

	// inventory actions
	getAllInventories: () => Promise<IpcResponse<InventoryBinding[]>>;
	getInventoryById: (
		id: string,
	) => Promise<IpcResponse<InventoryBinding | null>>;
	getInventoriesCount: () => Promise<IpcResponse<number>>;
	createInventory: (
		name: string,
		currency: CurrencyCode | null,
		userId: string,
	) => Promise<IpcResponse<InventoryBinding>>;
	updateInventory: (
		id: string,
		name: string | null,
		currency: CurrencyCode | null,
		userId: string,
	) => Promise<IpcResponse<InventoryBinding>>;
	adoptDeviceCurrency: (currency: CurrencyCode) => Promise<IpcResponse<void>>;
	deleteInventory: (id: string, userId: string) => Promise<IpcResponse<void>>;

	// dashboard actions
	getDueFromCustomers: (
		inventoryId: string,
	) => Promise<IpcResponse<number | null>>;
	getDueToProviders: (
		inventoryId: string,
	) => Promise<IpcResponse<number | null>>;
	getTotalProfit: (inventoryId: string) => Promise<IpcResponse<number | null>>;
	getTotalPurchasesAmount: (
		inventoryId: string,
	) => Promise<IpcResponse<number | null>>;
	getTotalSalesAmount: (
		inventoryId: string,
	) => Promise<IpcResponse<number | null>>;
	getAllOverduePayments: (
		inventoryId: string,
	) => Promise<IpcResponse<OverduePayments>>;
	getExpiringProducts: (
		inventoryId: string,
		days: number,
	) => Promise<IpcResponse<ExpiringBatch[]>>;
	getExpiredProducts: (
		inventoryId: string,
	) => Promise<IpcResponse<ExpiredBatch[]>>;
	getLowStockProducts: (
		inventoryId: string,
		threshold: number,
	) => Promise<IpcResponse<LowStockProduct[]>>;
	getTopUpcomingPayingCustomers: (
		inventoryId: string,
	) => Promise<IpcResponse<UpcomingPaymentDto[]>>;
	getTopUpcomingPayingProviders: (
		inventoryId: string,
	) => Promise<IpcResponse<UpcomingPaymentDto[]>>;
	getMonthlyChartData: (
		inventoryId: string,
	) => Promise<IpcResponse<MonthlyPoint[]>>;

	// users actions
	getUsers: () => Promise<IpcResponse<SafeUser[]>>;
	getUserById: (id: string) => Promise<IpcResponse<SafeUser | null>>;
	getUserByUsername: (
		username: string,
	) => Promise<IpcResponse<SafeUser | null>>;
	getUsersCount: () => Promise<IpcResponse<number>>;
	/** `userId` is null only for the first account, while no user exists. */
	createUser: (
		user: NewUser,
		userId: string | null,
	) => Promise<IpcResponse<SafeUser>>;
	updateUser: (
		id: string,
		data: UserUpdate,
		userId: string,
	) => Promise<IpcResponse<SafeUser>>;
	deleteUser: (id: string, userId: string) => Promise<IpcResponse<SafeUser>>;
	signIn: (
		username: string,
		password: string,
	) => Promise<IpcResponse<SafeUser | null>>;
	/** Checks the signed-in user's password by id; `null` when it is wrong. */
	unlockSession: (
		userId: string,
		password: string,
	) => Promise<IpcResponse<SafeUser | null>>;

	// products actions
	getAllProductsPaginated: (
		inventoryId: string,
		params: DataParams<Product, ProductWhereInput>,
	) => Promise<IpcResponse<{ data: Product[]; total: number }>>;
	getAllProducts: (inventoryId: string) => Promise<IpcResponse<ProductPick[]>>;
	getProductById: (id: string) => Promise<IpcResponse<Product | null>>;
	createProduct: (
		inventoryId: string,
		product: Product,
	) => Promise<IpcResponse<Product>>;
	updateProduct: (
		id: string,
		product: Product,
	) => Promise<IpcResponse<Product>>;
	deleteProduct: (id: string) => Promise<IpcResponse<Product>>;

	// product batches actions
	getAllProductBatchesPaginated: (
		inventoryId: string,
		params: ProductBatchListParams,
	) => Promise<IpcResponse<IpcPage<StockRowDto>>>;
	getAllProductBatches: (
		inventoryId: string,
	) => Promise<IpcResponse<BatchWithProductDto[]>>;
	getProductBatchById: (
		id: string,
	) => Promise<IpcResponse<(Product & ProductBatch) | null>>;
	createProductBatch: (
		inventoryId: string,
		input: ProductBatchInput,
	) => Promise<IpcResponse<ProductBatchDto>>;
	updateProductBatch: (
		id: string,
		input: ProductBatchInput,
	) => Promise<IpcResponse<ProductBatchDto>>;
	deleteProductBatch: (
		id: string,
		userId: string,
	) => Promise<IpcResponse<ProductBatchDto>>;

	// stock and payment history, needs attention (spec 010)
	getBatchHistory: (
		batchId: string,
	) => Promise<IpcResponse<BatchMovementDto[]>>;
	getSalePayments: (saleId: string) => Promise<IpcResponse<PaymentRecordDto[]>>;
	getPurchasePayments: (
		purchaseId: string,
	) => Promise<IpcResponse<PaymentRecordDto[]>>;
	listDataIssues: (
		inventoryId: string,
		userId: string,
	) => Promise<IpcResponse<DataIssueDto[]>>;
	acknowledgeDataIssue: (
		id: string,
		userId: string,
	) => Promise<IpcResponse<DataIssueDto>>;

	// conflict actions (spec 012)
	getConflict: (
		userId: string,
		id: string,
	) => Promise<IpcResponse<ConflictDetails>>;
	previewResolution: (
		userId: string,
		id: string,
		token: string,
		choice: ConflictChoice,
	) => Promise<IpcResponse<ResolutionPreview>>;
	resolveConflict: (
		userId: string,
		id: string,
		token: string,
		choice: ConflictChoice,
	) => Promise<IpcResponse<HistoryDetails>>;
	getUncoveredUnits: (
		userId: string,
		id: string,
		choice: ConflictChoice,
	) => Promise<IpcResponse<number>>;
	getConflictSummary: (userId: string) => Promise<IpcResponse<ConflictSummary>>;
	getConflictMarks: (userId: string) => Promise<IpcResponse<ConflictMark[]>>;
	listConflicts: (
		userId: string,
		filter: ConflictFilter,
	) => Promise<IpcResponse<ConflictListItem[]>>;
	listConflictHistory: (
		userId: string,
		page: number,
		pageSize: number,
		filter: ConflictFilter,
	) => Promise<IpcResponse<HistoryPage>>;
	getConflictHistory: (
		userId: string,
		entryId: string,
	) => Promise<IpcResponse<HistoryDetails>>;
	getRecordHistory: (
		userId: string,
		recordType: string,
		recordId: string,
	) => Promise<IpcResponse<HistoryItem[]>>;

	// customer actions
	getAllCustomersPaginated: (
		inventoryId: string,
		params: CustomerListParams,
	) => Promise<IpcResponse<IpcPage<CustomerDto>>>;
	getAllCustomers: (
		inventoryId: string,
	) => Promise<IpcResponse<CustomerPick[]>>;
	getCustomerById: (id: string) => Promise<IpcResponse<CustomerDto | null>>;
	createCustomer: (
		inventoryId: string,
		customer: CustomerInput,
		userId: string,
	) => Promise<IpcResponse<CustomerDto>>;
	updateCustomer: (
		id: string,
		customer: CustomerInput,
		userId: string,
	) => Promise<IpcResponse<CustomerDto>>;
	deleteCustomer: (
		id: string,
		userId: string,
	) => Promise<IpcResponse<CustomerDto>>;

	// provider actions
	getAllProvidersPaginated: (
		inventoryId: string,
		params: ProviderListParams,
	) => Promise<IpcResponse<IpcPage<ProviderDto>>>;
	getAllProviders: (
		inventoryId: string,
	) => Promise<IpcResponse<ProviderPick[]>>;
	getProviderById: (id: string) => Promise<IpcResponse<ProviderDto | null>>;
	createProvider: (
		inventoryId: string,
		provider: ProviderInput,
		userId: string,
	) => Promise<IpcResponse<ProviderDto>>;
	updateProvider: (
		id: string,
		provider: ProviderInput,
		userId: string,
	) => Promise<IpcResponse<ProviderDto>>;
	deleteProvider: (
		id: string,
		userId: string,
	) => Promise<IpcResponse<ProviderDto>>;

	// purchase actions
	getAllPurchasesPaginated: (
		inventoryId: string,
		params: PurchaseListParams,
	) => Promise<IpcResponse<IpcPage<PurchaseRowDto>>>;
	getAllPurchases: (
		inventoryId: string,
	) => Promise<IpcResponse<Pick<LegacyPurchase, "id" | "name">[]>>;
	getPurchaseById: (id: string) => Promise<IpcResponse<LegacyPurchase | null>>;
	createPurchase: (
		inventoryId: string,
		purchase: PurchaseInput,
	) => Promise<IpcResponse<PurchaseDto>>;
	updatePurchase: (
		id: string,
		payment: PurchasePaymentInput,
	) => Promise<IpcResponse<PurchaseDto>>;
	updatePurchaseWithItems: (
		inventoryId: string,
		id: string,
		purchase: PurchaseInput,
	) => Promise<IpcResponse<PurchaseDto>>;
	deletePurchase: (
		id: string,
		userId: string,
	) => Promise<IpcResponse<PurchaseDto>>;
	getAllPurchaseItems: (
		purchaseId: string,
	) => Promise<IpcResponse<PurchaseItemRowDto[]>>;
	getPurchasesByProviderId: (
		inventoryId: string,
		providerId: string,
	) => Promise<IpcResponse<ProviderPurchaseDto[]>>;

	// sales actions
	getAllSalesPaginated: (
		inventoryId: string,
		params: SaleListParams,
	) => Promise<IpcResponse<IpcPage<SaleRowDto>>>;
	getAllSales: (
		inventoryId: string,
	) => Promise<IpcResponse<Pick<Sale, "id" | "name">[]>>;
	getSaleById: (id: string) => Promise<IpcResponse<Sale | null>>;
	createSale: (
		inventoryId: string,
		sale: SaleInput,
	) => Promise<IpcResponse<SaleDto>>;
	updateSale: (
		id: string,
		payment: SalePaymentInput,
	) => Promise<IpcResponse<SaleDto>>;
	updateSaleWithItems: (
		inventoryId: string,
		id: string,
		sale: SaleInput,
	) => Promise<IpcResponse<SaleDto>>;
	deleteSale: (id: string, userId: string) => Promise<IpcResponse<SaleDto>>;
	getAllSaleItems: (saleId: string) => Promise<IpcResponse<SaleItemRowDto[]>>;
	getSalesByCustomerId: (
		inventoryId: string,
		customerId: string,
	) => Promise<IpcResponse<CustomerSaleDto[]>>;
}

export type PrintWebviewArgs = {
	jobName: string;
	header: string | null;
	pageLabels: { prefix: string; middle: string; suffix: string } | null;
};

const toBackendError = (error: unknown): BackendError => {
	const detail =
		typeof error === "object" &&
		error !== null &&
		"detail" in error &&
		typeof error.detail === "string"
			? error.detail
			: undefined;
	const code =
		typeof error === "object" &&
		error !== null &&
		"code" in error &&
		typeof error.code === "string" &&
		isBackendErrorCode(error.code)
			? error.code
			: "INTERNAL";
	return new BackendError(code, detail);
};

const runCommand = async <T>(command: Promise<T>): Promise<T> => {
	try {
		return await command;
	} catch (error) {
		throw toBackendError(error);
	}
};

export async function wrapCommandResult<T>(
	command: Promise<T>,
): Promise<IpcResponse<T>> {
	return { success: true, data: await runCommand(command) };
}

const rejectNotImplemented = (..._args: unknown[]): Promise<never> =>
	Promise.reject(new BackendError("NOT_IMPLEMENTED"));

const safelyInvoke = (operation: () => Promise<unknown> | unknown): void => {
	try {
		const result = operation();
		if (result instanceof Promise) {
			void result.catch(() => undefined);
		}
	} catch {
		// Native window APIs are unavailable outside a Tauri webview.
	}
};

const onWindowMaximized: BackendApi["onWindowMaximized"] = (callback) => {
	safelyInvoke(() =>
		listen<boolean>("window-maximized", (event) => callback(event.payload)),
	);
};

const minimizeWindow: BackendApi["minimizeWindow"] = () =>
	safelyInvoke(() => getCurrentWindow().minimize());
const maximizeWindow: BackendApi["maximizeWindow"] = () =>
	safelyInvoke(() => getCurrentWindow().maximize());
const closeWindow: BackendApi["closeWindow"] = () =>
	safelyInvoke(() => getCurrentWindow().close());
const setWindowTitle: BackendApi["setWindowTitle"] = (title) =>
	safelyInvoke(() => getCurrentWindow().setTitle(title));

type UpdateStatusValue = Awaited<ReturnType<typeof commands.getUpdateStatus>>;

/** Calls back once if the update is already in one of `states`, for a subscriber that arrives late. */
const replayUpdateStatus = (
	states: readonly UpdateStatusValue[],
	callback: () => void,
): void => {
	safelyInvoke(async () => {
		const status = await commands.getUpdateStatus();
		if (states.includes(status)) callback();
	});
};

/**
 * One native subscription per event, however often the UI subscribes (a component can remount). The newest
 * callback replaces the earlier one, because the earlier component is gone and its callback would only
 * repeat the work.
 */
const latestSubscriber = <T>(
	listen: (dispatch: (payload: T) => void) => Promise<unknown>,
): ((callback: (payload: T) => void) => void) => {
	let latest: ((payload: T) => void) | undefined;
	let listening = false;
	return (callback) => {
		latest = callback;
		if (!listening) {
			listening = true;
			safelyInvoke(() => listen((payload) => latest?.(payload)));
		}
	};
};

const subscribeUpdateAvailable = latestSubscriber<void>((dispatch) =>
	events.updateAvailable.listen(() => dispatch()),
);
const subscribeUpdateDownloaded = latestSubscriber<void>((dispatch) =>
	events.updateDownloaded.listen(() => dispatch()),
);
const subscribeUpdateError = latestSubscriber<{
	stage: "download" | "install";
}>((dispatch) => events.updateError.listen((event) => dispatch(event.payload)));

const onUpdateAvailable: BackendApi["onUpdateAvailable"] = (callback) => {
	subscribeUpdateAvailable(callback);
	replayUpdateStatus(["available", "downloading"], callback);
};

const onUpdateDownloaded: BackendApi["onUpdateDownloaded"] = (callback) => {
	subscribeUpdateDownloaded(callback);
	replayUpdateStatus(["downloaded"], callback);
};

const onUpdateError: BackendApi["onUpdateError"] = (callback) => {
	subscribeUpdateError(callback);
};

/** Every listener gets every event, and can stop listening even before the subscription is ready. */
const onDataChanged: BackendApi["onDataChanged"] = (listener) => {
	let disposed = false;
	let unlisten: (() => void) | undefined;
	void events.dataChanged
		.listen((event) => {
			if (!disposed) listener(event.payload.records);
		})
		.then((stop) => {
			if (disposed) stop();
			else unlisten = stop;
		})
		.catch(() => {});

	return () => {
		disposed = true;
		unlisten?.();
	};
};

/** Spec 009: true in Android and iOS builds. Synchronous, so it is known before the first render. */
export const isMobilePlatform = (): boolean => isMobileEnv(import.meta.env);

export const onBackButton: BackendApi["onBackButton"] = (handler) => {
	if (!isMobilePlatform()) return () => {};

	let disposed = false;
	let unregister: (() => void) | undefined;
	void import("@tauri-apps/api/app")
		.then(({ onBackButtonPress }) => onBackButtonPress(() => handler()))
		.then((listener) => {
			if (disposed) void listener.unregister();
			else
				unregister = () => {
					void listener.unregister();
				};
		})
		.catch(() => {});

	return () => {
		disposed = true;
		unregister?.();
	};
};

export const leaveApp: BackendApi["leaveApp"] = async () => {
	if (!isMobilePlatform()) return;
	await runCommand(commands.leaveApp());
};

export const printWebview: BackendApi["printWebview"] = async (args) => {
	if (!isMobilePlatform()) return "started";
	try {
		await runCommand(
			commands.printWebview(args.jobName, args.header, args.pageLabels),
		);
		return "started";
	} catch {
		return "failed";
	}
};

export const backend: BackendApi = {
	setWindowTitle,
	isMaximized: () => runCommand(commands.isMaximized()),
	platform: () => runCommand(commands.platform()),
	startupStatus: () => runCommand(commands.startupStatus()),
	onBackButton,
	leaveApp,
	printWebview,
	exportBackup: (admin, backupPassword) =>
		wrapCommandResult(commands.exportBackup(admin, backupPassword)),
	restoreBackup: (admin, backupPassword) =>
		wrapCommandResult(commands.restoreBackup(admin, backupPassword)),
	getSafetyCopy: () => wrapCommandResult(commands.getSafetyCopy()),
	restoreSafetyCopy: (admin) =>
		wrapCommandResult(commands.restoreSafetyCopy(admin)),
	deleteSafetyCopy: async (admin) => {
		await runCommand(commands.deleteSafetyCopy(admin));
		return { success: true, data: undefined };
	},
	onWindowMaximized,
	onUpdateAvailable,
	onUpdateDownloaded,
	onUpdateError,
	onDataChanged,
	downloadUpdate: () => safelyInvoke(() => commands.downloadUpdate()),
	installUpdate: () => safelyInvoke(() => commands.installUpdate()),
	takePreferencesImport: () => runCommand(commands.takePreferencesImport()),
	confirmPreferencesImport: async () => {
		await runCommand(commands.confirmPreferencesImport());
	},
	getOldAppStatus: () => runCommand(commands.getOldAppStatus()),
	answerOldAppRemoval: (accept) =>
		runCommand(commands.answerOldAppRemoval(accept)),
	closeWindow,
	maximizeWindow,
	minimizeWindow,
	restoreWindow: () => safelyInvoke(() => runCommand(commands.restoreWindow())),
	getAllInventories: () => wrapCommandResult(commands.getAllInventories()),
	getInventoryById: (id) => wrapCommandResult(commands.getInventoryById(id)),
	getInventoriesCount: () => wrapCommandResult(commands.getInventoriesCount()),
	createInventory: (name, currency, userId) =>
		wrapCommandResult(commands.createInventory(name, currency, userId)),
	updateInventory: (id, name, currency, userId) =>
		wrapCommandResult(commands.updateInventory(id, name, currency, userId)),
	adoptDeviceCurrency: async (currency) => {
		await runCommand(commands.adoptDeviceCurrency(currency));
		return { success: true, data: undefined };
	},
	deleteInventory: async (id, userId) => {
		await runCommand(commands.deleteInventory(id, userId));
		return { success: true, data: undefined };
	},
	createUser: (user, userId) =>
		wrapCommandResult(commands.createUser(user, userId)),
	getUsers: () => wrapCommandResult(commands.getUsers()),
	getUserById: (id) => wrapCommandResult(commands.getUserById(id)),
	getUserByUsername: (username) =>
		wrapCommandResult(commands.getUserByUsername(username)),
	getUsersCount: () => wrapCommandResult(commands.getUsersCount()),
	signIn: (username, password) =>
		wrapCommandResult(commands.signIn(username, password)),
	unlockSession: (userId, password) =>
		wrapCommandResult(commands.unlockSession(userId, password)),
	getConflictSummary: (userId) =>
		wrapCommandResult(commands.getConflictSummary(userId)),
	getConflictMarks: (userId) =>
		wrapCommandResult(commands.getConflictMarks(userId)),
	listConflicts: (userId, filter) =>
		wrapCommandResult(commands.listConflicts(userId, filter)),
	listConflictHistory: (userId, page, pageSize, filter) =>
		wrapCommandResult(
			commands.listConflictHistory(userId, page, pageSize, filter),
		),
	getConflictHistory: (userId, entryId) =>
		wrapCommandResult(commands.getConflictHistory(userId, entryId)),
	getRecordHistory: (userId, recordType, recordId) =>
		wrapCommandResult(commands.getRecordHistory(userId, recordType, recordId)),
	getConflict: (userId, id) => wrapCommandResult(commands.getConflict(userId, id)),
	previewResolution: (userId, id, token, choice) =>
		wrapCommandResult(commands.previewResolution(userId, id, token, choice)),
	resolveConflict: (userId, id, token, choice) =>
		wrapCommandResult(commands.resolveConflict(userId, id, token, choice)),
	getUncoveredUnits: (userId, id, choice) =>
		wrapCommandResult(commands.getUncoveredUnits(userId, id, choice)),
	updateUser: (id, data, userId) =>
		wrapCommandResult(commands.updateUser(id, data, userId)),
	deleteUser: (id, userId) =>
		wrapCommandResult(commands.deleteUser(id, userId)),
	getAllProductsPaginated: rejectNotImplemented,
	getAllProducts: (inventoryId) =>
		wrapCommandResult(commands.getProducts(inventoryId)),
	getProductById: rejectNotImplemented,
	createProduct: rejectNotImplemented,
	updateProduct: rejectNotImplemented,
	deleteProduct: rejectNotImplemented,
	getAllProductBatchesPaginated: (inventoryId, params) =>
		wrapCommandResult(commands.getProductBatchesPaginated(inventoryId, params)),
	getAllProductBatches: (inventoryId) =>
		wrapCommandResult(commands.getProductBatches(inventoryId)),
	getProductBatchById: rejectNotImplemented,
	createProductBatch: (inventoryId, input) =>
		wrapCommandResult(commands.createProductBatch(inventoryId, input)),
	updateProductBatch: (id, input) =>
		wrapCommandResult(commands.updateProductBatch(id, input)),
	deleteProductBatch: (id, userId) =>
		wrapCommandResult(commands.deleteProductBatch(id, userId)),
	getBatchHistory: (batchId) =>
		wrapCommandResult(commands.getBatchHistory(batchId)),
	getSalePayments: (saleId) =>
		wrapCommandResult(commands.getSalePayments(saleId)),
	getPurchasePayments: (purchaseId) =>
		wrapCommandResult(commands.getPurchasePayments(purchaseId)),
	listDataIssues: (inventoryId, userId) =>
		wrapCommandResult(commands.listDataIssues(inventoryId, userId)),
	acknowledgeDataIssue: (id, userId) =>
		wrapCommandResult(commands.acknowledgeDataIssue(id, userId)),
	getAllCustomersPaginated: (inventoryId, params) =>
		wrapCommandResult(commands.getCustomersPaginated(inventoryId, params)),
	getAllCustomers: (inventoryId) =>
		wrapCommandResult(commands.getCustomers(inventoryId)),
	getCustomerById: (id) => wrapCommandResult(commands.getCustomerById(id)),
	createCustomer: (inventoryId, customer, userId) =>
		wrapCommandResult(commands.createCustomer(inventoryId, customer, userId)),
	updateCustomer: (id, customer, userId) =>
		wrapCommandResult(commands.updateCustomer(id, customer, userId)),
	deleteCustomer: (id, userId) =>
		wrapCommandResult(commands.deleteCustomer(id, userId)),
	getAllProvidersPaginated: (inventoryId, params) =>
		wrapCommandResult(commands.getProvidersPaginated(inventoryId, params)),
	getAllProviders: (inventoryId) =>
		wrapCommandResult(commands.getProviders(inventoryId)),
	getProviderById: (id) => wrapCommandResult(commands.getProviderById(id)),
	createProvider: (inventoryId, provider, userId) =>
		wrapCommandResult(commands.createProvider(inventoryId, provider, userId)),
	updateProvider: (id, provider, userId) =>
		wrapCommandResult(commands.updateProvider(id, provider, userId)),
	deleteProvider: (id, userId) =>
		wrapCommandResult(commands.deleteProvider(id, userId)),
	getAllPurchasesPaginated: (inventoryId, params) =>
		wrapCommandResult(commands.getPurchasesPaginated(inventoryId, params)),
	getAllPurchases: rejectNotImplemented,
	getPurchaseById: rejectNotImplemented,
	createPurchase: (inventoryId, purchase) =>
		wrapCommandResult(commands.createPurchase(inventoryId, purchase)),
	updatePurchase: (id, payment) =>
		wrapCommandResult(commands.updatePurchase(id, payment)),
	updatePurchaseWithItems: (inventoryId, id, purchase) =>
		wrapCommandResult(
			commands.updatePurchaseWithItems(inventoryId, id, purchase),
		),
	deletePurchase: (id, userId) =>
		wrapCommandResult(commands.deletePurchase(id, userId)),
	getAllPurchaseItems: (purchaseId) =>
		wrapCommandResult(commands.getPurchaseItems(purchaseId)),
	getPurchasesByProviderId: (inventoryId, providerId) =>
		wrapCommandResult(commands.getProviderPurchases(inventoryId, providerId)),
	getAllSalesPaginated: (inventoryId, params) =>
		wrapCommandResult(commands.getSalesPaginated(inventoryId, params)),
	getAllSales: rejectNotImplemented,
	getSaleById: rejectNotImplemented,
	createSale: (inventoryId, sale) =>
		wrapCommandResult(commands.createSale(inventoryId, sale)),
	updateSale: (id, payment) =>
		wrapCommandResult(commands.updateSale(id, payment)),
	updateSaleWithItems: (inventoryId, id, sale) =>
		wrapCommandResult(commands.updateSaleWithItems(inventoryId, id, sale)),
	deleteSale: (id, userId) =>
		wrapCommandResult(commands.deleteSale(id, userId)),
	getAllSaleItems: (saleId) => wrapCommandResult(commands.getSaleItems(saleId)),
	getSalesByCustomerId: (inventoryId, customerId) =>
		wrapCommandResult(commands.getCustomerSales(inventoryId, customerId)),
	getDueFromCustomers: (inventoryId) =>
		wrapCommandResult(commands.getDueFromCustomers(inventoryId)),
	getDueToProviders: (inventoryId) =>
		wrapCommandResult(commands.getDueToProviders(inventoryId)),
	getTotalProfit: (inventoryId) =>
		wrapCommandResult(commands.getTotalProfit(inventoryId)),
	getTotalPurchasesAmount: (inventoryId) =>
		wrapCommandResult(commands.getTotalPurchasesAmount(inventoryId)),
	getTotalSalesAmount: (inventoryId) =>
		wrapCommandResult(commands.getTotalSalesAmount(inventoryId)),
	getAllOverduePayments: (inventoryId) =>
		wrapCommandResult(commands.getAllOverduePayments(inventoryId)),
	getExpiringProducts: (inventoryId, days) =>
		wrapCommandResult(commands.getExpiringProducts(inventoryId, days)),
	getExpiredProducts: (inventoryId) =>
		wrapCommandResult(commands.getExpiredProducts(inventoryId)),
	getLowStockProducts: (inventoryId, threshold) =>
		wrapCommandResult(commands.getLowStockProducts(inventoryId, threshold)),
	getTopUpcomingPayingCustomers: (inventoryId) =>
		wrapCommandResult(commands.getTopUpcomingPayingCustomers(inventoryId)),
	getTopUpcomingPayingProviders: (inventoryId) =>
		wrapCommandResult(commands.getTopUpcomingPayingProviders(inventoryId)),
	getMonthlyChartData: (inventoryId) =>
		wrapCommandResult(commands.getMonthlyChartData(inventoryId)),
};
