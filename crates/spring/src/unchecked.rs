//! Whether an exception a Java declaration names is an unchecked one.
//!
//! Told from the file alone: a class the file declares is followed through
//! its `extends`, and any other name is resolved through the imports against
//! a list of the JDK's, Spring's and Jakarta's unchecked exceptions. A name
//! that stays unknown (a project class of another file, a library's own)
//! counts as checked, so a caller leaving unchecked ones out never loses one
//! that matters.

use tree_sitter::Tree;

use crate::JAVA;
use crate::imports::imported_paths;
use crate::methods::find_class_node;

/// Unchecked exceptions by package, simple names separated by spaces.
const UNCHECKED: &[(&str, &str)] = &[
    (
        "java.lang",
        "AbstractMethodError ArithmeticException ArrayIndexOutOfBoundsException ArrayStoreException AssertionError \
         BootstrapMethodError ClassCastException ClassCircularityError ClassFormatError \
         EnumConstantNotPresentException Error ExceptionInInitializerError IllegalAccessError \
         IllegalArgumentException IllegalCallerException IllegalMonitorStateException IllegalStateException \
         IllegalThreadStateException IncompatibleClassChangeError IndexOutOfBoundsException InstantiationError \
         InternalError LayerInstantiationException LinkageError MatchException NegativeArraySizeException \
         NoClassDefFoundError NoSuchFieldError NoSuchMethodError NullPointerException NumberFormatException \
         OutOfMemoryError RuntimeException SecurityException StackOverflowError StringIndexOutOfBoundsException \
         ThreadDeath TypeNotPresentException UnknownError UnsatisfiedLinkError UnsupportedClassVersionError \
         UnsupportedOperationException VerifyError VirtualMachineError WrongThreadException",
    ),
    ("java.io", "IOError UncheckedIOException"),
    ("java.lang.invoke", "WrongMethodTypeException"),
    (
        "java.lang.reflect",
        "GenericSignatureFormatError InaccessibleObjectException MalformedParameterizedTypeException \
         MalformedParametersException UndeclaredThrowableException",
    ),
    (
        "java.nio",
        "BufferOverflowException BufferUnderflowException InvalidMarkException ReadOnlyBufferException",
    ),
    (
        "java.nio.channels",
        "AcceptPendingException AlreadyBoundException AlreadyConnectedException CancelledKeyException \
         ClosedSelectorException ConnectionPendingException IllegalBlockingModeException \
         IllegalChannelGroupException IllegalSelectorException NoConnectionPendingException \
         NonReadableChannelException NonWritableChannelException NotYetBoundException NotYetConnectedException \
         OverlappingFileLockException ReadPendingException ShutdownChannelGroupException \
         UnresolvedAddressException UnsupportedAddressTypeException WritePendingException",
    ),
    (
        "java.nio.charset",
        "CoderMalfunctionError IllegalCharsetNameException UnsupportedCharsetException",
    ),
    (
        "java.nio.file",
        "ClosedDirectoryStreamException ClosedFileSystemException ClosedWatchServiceException \
         DirectoryIteratorException FileSystemAlreadyExistsException FileSystemNotFoundException \
         InvalidPathException ProviderMismatchException ProviderNotFoundException ReadOnlyFileSystemException",
    ),
    (
        "java.security",
        "AccessControlException InvalidParameterException ProviderException",
    ),
    ("java.time", "DateTimeException"),
    ("java.time.format", "DateTimeParseException"),
    ("java.time.temporal", "UnsupportedTemporalTypeException"),
    ("java.time.zone", "ZoneRulesException"),
    (
        "java.util",
        "ConcurrentModificationException DuplicateFormatFlagsException EmptyStackException \
         FormatFlagsConversionMismatchException FormatterClosedException IllegalFormatCodePointException \
         IllegalFormatConversionException IllegalFormatException IllegalFormatFlagsException \
         IllegalFormatPrecisionException IllegalFormatWidthException IllformedLocaleException \
         InputMismatchException MissingFormatArgumentException MissingFormatWidthException \
         MissingResourceException NoSuchElementException ServiceConfigurationError \
         UnknownFormatConversionException UnknownFormatFlagsException",
    ),
    (
        "java.util.concurrent",
        "CancellationException CompletionException RejectedExecutionException StructureViolationException",
    ),
    ("java.util.regex", "PatternSyntaxException"),
    (
        "jakarta.persistence",
        "EntityExistsException EntityNotFoundException LockTimeoutException NoResultException \
         NonUniqueResultException OptimisticLockException PersistenceException PessimisticLockException \
         QueryTimeoutException RollbackException TransactionRequiredException",
    ),
    (
        "jakarta.validation",
        "ConstraintViolationException ValidationException",
    ),
    ("org.springframework.core", "NestedRuntimeException"),
    (
        "org.springframework.core.convert",
        "ConversionException ConversionFailedException ConverterNotFoundException",
    ),
    (
        "org.springframework.core.task",
        "TaskRejectedException TaskTimeoutException",
    ),
    (
        "org.springframework.dao",
        "CannotAcquireLockException CannotSerializeTransactionException CleanupFailureDataAccessException \
         ConcurrencyFailureException DataAccessException DataAccessResourceFailureException \
         DataIntegrityViolationException DataRetrievalFailureException DeadlockLoserDataAccessException \
         DuplicateKeyException EmptyResultDataAccessException IncorrectResultSizeDataAccessException \
         IncorrectUpdateSemanticsDataAccessException InvalidDataAccessApiUsageException \
         InvalidDataAccessResourceUsageException NonTransientDataAccessException \
         NonTransientDataAccessResourceException OptimisticLockingFailureException \
         PermissionDeniedDataAccessException PessimisticLockingFailureException QueryTimeoutException \
         RecoverableDataAccessException TransientDataAccessException TransientDataAccessResourceException \
         TypeMismatchDataAccessException UncategorizedDataAccessException",
    ),
    (
        "org.springframework.http.converter",
        "HttpMessageConversionException HttpMessageNotReadableException HttpMessageNotWritableException",
    ),
    (
        "org.springframework.transaction",
        "CannotCreateTransactionException HeuristicCompletionException IllegalTransactionStateException \
         InvalidIsolationLevelException InvalidTimeoutException NestedTransactionNotSupportedException \
         NoTransactionException TransactionException TransactionSuspensionNotSupportedException \
         TransactionSystemException TransactionTimedOutException TransactionUsageException \
         UnexpectedRollbackException",
    ),
    ("org.springframework.web", "ErrorResponseException"),
    (
        "org.springframework.web.client",
        "HttpClientErrorException HttpServerErrorException HttpStatusCodeException ResourceAccessException \
         RestClientException RestClientResponseException UnknownContentTypeException \
         UnknownHttpStatusCodeException",
    ),
    (
        "org.springframework.web.multipart",
        "MaxUploadSizeExceededException MultipartException",
    ),
    (
        "org.springframework.web.server",
        "MethodNotAllowedException MissingRequestValueException NotAcceptableStatusException \
         ResponseStatusException ServerErrorException ServerWebInputException \
         UnsupportedMediaTypeStatusException",
    ),
];

/// Whether `name`, as the Java file `source` writes it, is known to be an
/// unchecked exception.
pub(crate) fn is_unchecked_exception(tree: &Tree, source: &str, name: &str) -> bool {
    let mut name = name;
    let mut followed = Vec::new();
    // Code being typed can make a class extend itself, hence `followed`.
    while !name.contains('.')
        && !followed.contains(&name)
        && let Some(class) = find_class_node(tree.root_node(), source, name)
    {
        followed.push(name);
        let Some(parent) = class.child_by_field_name("superclass").and_then(|s| s.named_child(0)) else {
            return false;
        };
        name = &source[parent.byte_range()];
    }
    if followed.contains(&name) {
        return false;
    }
    if let Some((package, simple)) = name.rsplit_once('.') {
        return is_listed(package, simple);
    }

    let imports = imported_paths(tree.root_node(), source, JAVA);
    // An import of this very name wins over `java.lang` and over any `.*`.
    if let Some(package) = imports
        .iter()
        .filter_map(|path| path.rsplit_once('.'))
        .find_map(|(package, simple)| (simple == name).then_some(package))
    {
        return is_listed(package, name);
    }
    is_listed("java.lang", name)
        || imports
            .iter()
            .filter_map(|path| path.strip_suffix(".*"))
            .any(|package| is_listed(package, name))
}

fn is_listed(package: &str, simple_name: &str) -> bool {
    UNCHECKED
        .iter()
        .any(|(listed, names)| *listed == package && names.split_whitespace().any(|name| name == simple_name))
}

#[cfg(test)]
#[path = "unchecked_test.rs"]
mod unchecked_test;
