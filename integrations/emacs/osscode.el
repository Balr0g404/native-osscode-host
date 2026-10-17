;;; osscode.el --- VS Code extensions in Emacs, through native-osscode-lsp  -*- lexical-binding: t; -*-

;; Language features come through eglot.  What this adds is the answer to
;; `osscode/ask' (the questions extensions ask the person; see
;; docs/EDITOR-PROTOCOL.md) and a command to run the extensions' commands.
;;
;;   (require 'osscode)
;;   (osscode-setup :server "/path/to/native-osscode-lsp"
;;                  :runtime "/path/to/native-osscode-host/runtimes/node/host.js"
;;                  :extensions-dir "~/.local/share/osscode/extensions"
;;                  :modes '((typescript-ts-mode :language-id "typescript")
;;                           (php-mode :language-id "php")))
;;
;; Then M-x eglot in a buffer of one of those modes, or add `eglot-ensure' to
;; their hooks.

;;; Code:

(require 'cl-lib)
(require 'eglot)
(require 'jsonrpc)

(defvar osscode--server-command nil
  "The command line that starts native-osscode-lsp.")

(cl-defun osscode-setup (&key server runtime extensions-dir modes)
  "Register native-osscode-lsp with eglot for MODES.
SERVER is the binary, RUNTIME the host's runtimes/node/host.js,
EXTENSIONS-DIR the folder of extensions.  Each element of MODES is a major
mode or (MODE :language-id ID), as `eglot-server-programs' takes them."
  (setq osscode--server-command
        (list (expand-file-name server) "--runtime" (expand-file-name runtime)
              "--extensions-dir" (expand-file-name extensions-dir)))
  (add-to-list 'eglot-server-programs (cons modes osscode--server-command)))

;; The client says it answers `osscode/ask'.
(cl-defmethod eglot-client-capabilities :around (_server)
  (let ((capabilities (cl-call-next-method)))
    (plist-put capabilities :experimental
               (list :osscode (list :asks t)))))

;;; The answers.

(defun osscode--owner (params)
  (format "[%s] " (or (plist-get params :extension) "?")))

(defun osscode--labels (items)
  "An alist (LABEL . INDEX) of the choosable ITEMS, a vector of plists."
  (let ((index -1) (found nil))
    (mapc (lambda (item)
            (setq index (1+ index))
            (unless (eq (plist-get item :separator) t)
              (push (cons (concat (plist-get item :label)
                                  (let ((more (plist-get item :description)))
                                    (if more (concat "  " more) "")))
                          index)
                    found)))
          items)
    (nreverse found)))

(defun osscode--unique (candidates)
  "CANDIDATES (LABEL . INDEX) with labels that differ: a second \"a\" is \"a (2)\"."
  (let ((seen (make-hash-table :test #'equal)))
    (mapcar (lambda (candidate)
              (let* ((label (car candidate))
                     (times (puthash label (1+ (gethash label seen 0)) seen)))
                (cons (if (> times 1) (format "%s (%d)" label times) label) (cdr candidate))))
            candidates)))

(defun osscode--choose (prompt candidates)
  "The index of the chosen one of CANDIDATES (LABEL . INDEX), or nil."
  (let* ((candidates (osscode--unique candidates))
         (enable-recursive-minibuffers t)
         (label (completing-read prompt (mapcar #'car candidates) nil t)))
    (and (not (string-empty-p label)) (cdr (assoc label candidates)))))

(defun osscode--input-box (params)
  (let* ((prompt (concat (osscode--owner params)
                         (or (plist-get params :prompt) (plist-get params :title) "")
                         ": "))
         (prompt (if-let* ((why (plist-get params :validation_message)))
                     (concat why "\n" prompt)
                   prompt))
         (text (if (eq (plist-get params :password) t)
                   (read-passwd prompt)
                 (let ((enable-recursive-minibuffers t))
                   (read-string prompt (plist-get params :value))))))
    (list :text text)))

(defun osscode--quick-pick (params)
  (let* ((candidates (osscode--labels (plist-get params :items)))
         (prompt (concat (osscode--owner params)
                         (or (plist-get params :title) (plist-get params :placeholder) "") ": ")))
    (if (eq (plist-get params :can_pick_many) t)
        ;; Pick and unpick until "Done" (a label may hold a comma, so no
        ;; `completing-read-multiple').
        (let ((ticked (make-hash-table))
              (done nil)
              (cancelled nil))
          (cl-loop for item across (plist-get params :items)
                   for index from 0
                   when (eq (plist-get item :picked) t) do (puthash index t ticked))
          (while (not (or done cancelled))
            (let* ((entries (cons (cons ">> Done" -1)
                                  (mapcar (lambda (candidate)
                                            (cons (format "%s %s" (if (gethash (cdr candidate) ticked) "[x]" "[ ]") (car candidate))
                                                  (cdr candidate)))
                                          candidates)))
                   (index (osscode--choose prompt entries)))
              (cond ((null index) (setq cancelled t))
                    ((= index -1) (setq done t))
                    ((gethash index ticked) (remhash index ticked))
                    (t (puthash index t ticked)))))
          (list :choices (if cancelled []
                           (vconcat (sort (cl-loop for index being the hash-keys of ticked collect index) #'<)))))
      (let ((index (osscode--choose prompt candidates)))
        (list :choices (if index (vector index) []))))))

(defun osscode--message (params)
  (let* ((buttons (append (plist-get params :items) nil))
         (text (concat (osscode--owner params) (plist-get params :message)
                       (if-let* ((detail (plist-get params :detail))) (concat "\n" detail) ""))))
    (if (null buttons)
        (progn (message "%s" text) (list :choices []))
      (let* ((index -1)
             (candidates (mapcar (lambda (label) (setq index (1+ index)) (cons label index)) buttons))
             (chosen (osscode--choose (concat text " ") candidates)))
        (list :choices (if chosen (vector chosen) []))))))

(defun osscode--file-dialog (params saving)
  (let* ((default (and (plist-get params :default_uri)
                       (osscode--uri-to-file (plist-get params :default_uri))))
         (prompt (concat (osscode--owner params)
                         (or (plist-get params :title) (if saving "Save as: " "Open: "))))
         (file (condition-case nil
                   (read-file-name prompt (and default (file-name-directory default)) default nil
                                   (and default (file-name-nondirectory default)))
                 (quit nil))))
    (list :uris (if (and file (not (string-empty-p file)))
                    (vector (osscode--file-to-uri (expand-file-name file)))
                  []))))

(defun osscode--uri-to-file (uri)
  (eglot-uri-to-path uri))

(defun osscode--file-to-uri (file)
  (eglot-path-to-uri file))

(defun osscode--show-document (params)
  (let ((ok (ignore-errors
              (find-file (osscode--uri-to-file (plist-get params :uri)))
              (when-let* ((range (plist-get params :selection)))
                (let ((start (eglot--lsp-position-to-point (plist-get range :start)))
                      (end (eglot--lsp-position-to-point (plist-get range :end))))
                  (goto-char start)
                  (set-mark end)
                  (activate-mark)))
              t)))
    (list :done (if ok t :json-false))))

(defun osscode--save-documents (params)
  (let ((ok (ignore-errors
              (if-let* ((uri (plist-get params :uri)))
                  (with-current-buffer (or (find-buffer-visiting (osscode--uri-to-file uri))
                                           (error "not open"))
                    (save-buffer))
                (save-some-buffers t))
              t)))
    (list :done (if ok t :json-false))))

(defun osscode--save-document-as (params)
  (let* ((buffer (find-buffer-visiting (osscode--uri-to-file (plist-get params :uri))))
         (file (and buffer
                    (let ((enable-recursive-minibuffers t))
                      (read-file-name (concat (osscode--owner params) "Save as: ") nil
                                      (osscode--uri-to-file (plist-get params :uri))))))
         (ok (and file (not (string-empty-p file))
                  (ignore-errors
                    (with-current-buffer buffer (write-file file))
                    t))))
    (list :uris (if ok (vector (osscode--file-to-uri (expand-file-name file))) []))))

(defun osscode--set-language (params)
  ;; Emacs names modes, not languages: the mode `ID-mode' or `ID-ts-mode'.
  (let* ((id (plist-get params :language_id))
         (mode (cl-find-if #'fboundp (mapcar #'intern (list (concat id "-ts-mode") (concat id "-mode")))))
         (buffer (find-buffer-visiting (osscode--uri-to-file (plist-get params :uri)))))
    (if (and mode buffer)
        (progn (with-current-buffer buffer (funcall mode)) (list :done t))
      (list :done :json-false))))

(defconst osscode--commands
  '(("workbench.action.files.save" . save-buffer)
    ("workbench.action.files.saveAll" . save-some-buffers)
    ("workbench.action.closeActiveEditor" . kill-current-buffer)
    ("editor.action.formatDocument" . eglot-format-buffer)
    ("editor.action.rename" . eglot-rename)
    ("editor.action.revealDefinition" . xref-find-definitions)
    ("editor.action.quickFix" . eglot-code-actions)
    ("undo" . undo)
    ("redo" . undo-redo))
  "The editor's own commands extensions run most, as Emacs's.")

(defun osscode--execute-command (params)
  (let ((command (cdr (assoc (plist-get params :command) osscode--commands))))
    (if (and command (ignore-errors (call-interactively command) t))
        (list :text "null")
      (list :text nil))))

(defun osscode--answer (params)
  "The result of `osscode/ask' for PARAMS; nil is a dismissal."
  (pcase (plist-get params :kind)
    ("input_box" (osscode--input-box params))
    ("quick_pick" (osscode--quick-pick params))
    ("message" (osscode--message params))
    ("open_dialog" (osscode--file-dialog params nil))
    ("save_dialog" (osscode--file-dialog params t))
    ("show_document" (osscode--show-document params))
    ("open_external"
     (let ((uri (plist-get params :uri)))
       (list :done (if (string-match-p "\\`\\(https?\\|mailto\\):" uri)
                       (progn (browse-url uri) t)
                     :json-false))))
    ("clipboard_read" (list :text (or (ignore-errors (current-kill 0 t)) "")))
    ("clipboard_write" (kill-new (plist-get params :text)) (list :done t))
    ("save_documents" (osscode--save-documents params))
    ("save_document_as" (osscode--save-document-as params))
    ("set_language" (osscode--set-language params))
    ("execute_command" (osscode--execute-command params))
    (_ nil)))

(cl-defmethod eglot-handle-request (_server (_method (eql osscode/ask)) &rest params)
  "The person is asked what an extension wants to know."
  ;; Handlers run in a temporary buffer: the editor's commands (save, format...)
  ;; act on the one the person is looking at.
  (condition-case error
      (with-current-buffer (window-buffer (selected-window))
        (osscode--answer params))
    (quit nil)
    (error (message "osscode: %s" (error-message-string error)) nil)))

;;; Commands.

(defun osscode-commands ()
  "Run one of the commands the extensions declare."
  (interactive)
  (let* ((server (eglot-current-server))
         (commands (and server
                        (plist-get (eglot--capabilities server) :executeCommandProvider)))
         (list (append (plist-get commands :commands) nil)))
    (unless list (user-error "osscode: no extension command"))
    (let ((command (completing-read "Extension command: " list nil t)))
      (message "%S" (jsonrpc-request server :workspace/executeCommand
                                     (list :command command :arguments []))))))

(provide 'osscode)
;;; osscode.el ends here
